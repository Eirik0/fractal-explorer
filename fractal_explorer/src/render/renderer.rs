use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use super::pass::PASSES;
use super::task::{RenderResult, RenderTask, interrupt};
use super::work::RenderWork;
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::fractals::Fractal;
use crate::palette::Palette;
use crate::safe_image::SafeImage;
use crate::thread_worker::{CompletionHandler, ThreadWorker};

pub const INITIAL_IMAGE_SIZE: Size<u32> = Size::new(800, 600);
const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));

#[derive(Debug, Clone)]
pub enum Command {
  SetSize { size: Size<u32> },
  Pan { offset: Point<f64> },
  Zoom { center: Point<f64>, delta: f64 },
  SetFractalSettings { fractal: Fractal },
  SetRenderSettings { max_iterations: u32 },
  SetColorSettings { palette: Palette },
  SetThreadCount { thread_count: usize },
}

#[derive(Debug)]
pub enum Message {
  Render { command: Command },
  WorkerAvailable { worker: ThreadWorker<RenderTask>, result: RenderResult },
  Pause,
}

struct WorkerControl {
  interrupt_flag: Arc<AtomicU8>,
  samples_remaining: Arc<AtomicU64>,
}

pub struct Renderer {
  fractal: Fractal,
  max_iterations: u32,
  palette: Arc<Palette>,
  max_threads: usize,
  thread_count: usize,
  image: Arc<Mutex<Arc<SafeImage>>>,
  cartesian_space: CartesianSpace,
  receiver: mpsc::Receiver<Message>,
  available_workers: Vec<ThreadWorker<RenderTask>>,
  active_tasks: HashMap<usize, WorkerControl>,
}

impl Renderer {
  pub fn new(
    max_threads: usize,
    thread_count: usize,
    image: Arc<Mutex<Arc<SafeImage>>>,
    sender: &mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
  ) -> Self {
    let max_threads = max_threads.max(1);
    let thread_count = thread_count.clamp(1, max_threads);
    let mut available_workers = Vec::with_capacity(max_threads);

    for i in 0..max_threads {
      let completion_handler = WorkerCompletionHandler { sender: sender.clone() };
      let worker = ThreadWorker::spawn(i, completion_handler).expect("failed to spawn ThreadWorker");
      available_workers.push(worker);
    }

    let cartesian_space = CartesianSpace::new(INITIAL_IMAGE_SIZE, INITIAL_BOUNDS);

    Self {
      fractal: Fractal::Mandelbrot,
      max_iterations: 100_000,
      palette: Arc::new(Palette::default()),
      max_threads,
      thread_count,
      image,
      cartesian_space,
      receiver,
      available_workers,
      active_tasks: HashMap::new(),
    }
  }

  pub fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      match message {
        Message::Render { command } => self.process_request(Some(command)),
        Message::WorkerAvailable { worker, result } => self.handle_worker_result(worker, &result),
        Message::Pause => self.process_request(None),
      }
    }
  }

  fn handle_worker_result(&mut self, worker: ThreadWorker<RenderTask>, result: &RenderResult) {
    match result {
      RenderResult::Split { left_work, right_work } => {
        self.start_worker(&worker, *left_work);

        if let Some(right_work) = right_work
          && self.active_tasks.len() < self.thread_count
          && let Some(other_worker) = self.available_workers.pop()
        {
          self.start_worker(&other_worker, *right_work);
        }
      }
      RenderResult::Complete => {
        let _ = self.active_tasks.remove(&worker.id());
        self.available_workers.push(worker);
        if self.active_tasks.len() < self.thread_count {
          self.interrupt_slowest_task();
        }
      }
      RenderResult::Cancelled => unreachable!("Cancelled results only occur in wait_for_workers"),
    }
  }

  fn interrupt_slowest_task(&self) {
    if let Some(slowest_task) = self.active_tasks.values().max_by_key(|task| task.samples_remaining.load(Ordering::Relaxed)) {
      // It doesn't matter if the work completes before the task is interrupted because we recreate the flag in start_work
      slowest_task.interrupt_flag.store(interrupt::SPLIT, Ordering::SeqCst);
    }
  }

  fn process_request(&mut self, initial_command: Option<Command>) {
    for task in self.active_tasks.values() {
      task.interrupt_flag.store(interrupt::CANCEL, Ordering::SeqCst);
    }
    let messages = self.wait_for_workers();
    self.active_tasks.clear();

    let mut should_render = initial_command.map(|c| self.apply_command(c)).is_some();

    for message in messages {
      match message {
        Message::Render { command } => {
          self.apply_command(command);
          should_render = true;
        }
        Message::Pause => should_render = false,
        Message::WorkerAvailable { .. } => unreachable!("wait_for_workers does not return WorkerAvailable messages"),
      }
    }

    if should_render {
      self.render();
    }
  }

  fn apply_command(&mut self, command: Command) {
    match command {
      Command::SetSize { size } => {
        self.maybe_resize_image(size);
        self.cartesian_space.set_image_size(size);
      }
      Command::Pan { offset } => self.cartesian_space.translate(Point::new(-offset.x, -offset.y)),
      Command::Zoom { center, delta } => {
        // A delta of 100 is typical for scrolling down.
        let zoom_factor = -delta * 0.001;
        self.cartesian_space.zoom(center, zoom_factor);
      }
      Command::SetFractalSettings { fractal } => self.fractal = fractal,
      Command::SetRenderSettings { max_iterations } => self.max_iterations = max_iterations,
      Command::SetColorSettings { palette } => self.palette = Arc::new(palette),
      Command::SetThreadCount { thread_count } => {
        self.thread_count = thread_count.clamp(1, self.max_threads);
      }
    }
  }

  /// Blocks until all workers are available, collecting any other messages received in the meantime.
  fn wait_for_workers(&mut self) -> Vec<Message> {
    let mut messages = Vec::new();
    while self.available_workers.len() < self.max_threads {
      let message = self.receiver.recv().expect("failed to receive message");
      match message {
        Message::WorkerAvailable { worker, result: _ } => self.available_workers.push(worker),
        _ => messages.push(message),
      }
    }
    messages
  }

  fn maybe_resize_image(&self, size: Size<u32>) {
    let mut guard = self.image.lock().expect("failed to lock image buffer");
    if guard.size() != size {
      *guard = Arc::new(SafeImage::new(size));
    }
  }

  fn render(&mut self) {
    let mut sub_images = vec![self.image.lock().expect("failed to lock image buffer").as_view()];

    // Keep splitting the largest image until there is an image for each active thread.
    while sub_images.len() < self.thread_count {
      let (index, _) =
        sub_images.iter().enumerate().max_by_key(|(_, img)| img.bounds().size.area()).expect("images vector is empty");
      if sub_images[index].bounds().size.area() <= 1 {
        break;
      }
      let image = sub_images.remove(index);
      let (left, right) = if image.is_landscape() { image.split_vertically() } else { image.split_horizontally() };
      sub_images.push(left);
      sub_images.push(right);
    }

    // Collect workers and sub_images first to release the mutable borrow on self.available_workers
    let worker_start = self.available_workers.len() - sub_images.len();
    let workers_and_images: Vec<_> = self.available_workers.drain(worker_start..).zip(sub_images).collect();

    for (worker, sub_image) in workers_and_images {
      let work = RenderWork::new(sub_image, Point::new(0, 0), 0);
      self.start_worker(&worker, work);
    }
  }

  fn start_worker(&mut self, worker: &ThreadWorker<RenderTask>, work: RenderWork) {
    let interrupt_flag = Arc::new(AtomicU8::new(interrupt::NONE));
    let samples_remaining = Arc::new(AtomicU64::new(work.count_remaining_samples()));
    let task = RenderTask {
      fractal: self.fractal,
      max_iterations: self.max_iterations,
      palette: self.palette.clone(),
      work,
      cartesian_space: self.cartesian_space,
      passes: PASSES,
      interrupt_flag: interrupt_flag.clone(),
      samples_remaining: samples_remaining.clone(),
    };

    worker.work_on(task).expect("failed to work on task");
    let _ = self.active_tasks.insert(worker.id(), WorkerControl { interrupt_flag, samples_remaining });
  }
}

#[derive(Debug)]
struct WorkerCompletionHandler {
  sender: mpsc::Sender<Message>,
}

impl CompletionHandler<RenderTask> for WorkerCompletionHandler {
  fn on_complete(&self, worker: &ThreadWorker<RenderTask>, result: RenderResult) {
    self
      .sender
      .send(Message::WorkerAvailable { worker: worker.clone(), result })
      .expect("failed to send worker available message");
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_thread_count_clamping() {
    let (sender, receiver) = mpsc::channel();
    let image = Arc::new(Mutex::new(Arc::new(SafeImage::new(Size::new(8, 8)))));
    let mut renderer = Renderer::new(4, 3, image, &sender, receiver);

    assert_eq!(renderer.max_threads, 4);
    assert_eq!(renderer.thread_count, 3);

    renderer.apply_command(Command::SetThreadCount { thread_count: 2 });
    assert_eq!(renderer.thread_count, 2);

    renderer.apply_command(Command::SetThreadCount { thread_count: 0 });
    assert_eq!(renderer.thread_count, 1);

    renderer.apply_command(Command::SetThreadCount { thread_count: 99 });
    assert_eq!(renderer.thread_count, 4);
  }
}
