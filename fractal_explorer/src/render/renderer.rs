use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use super::config::RenderConfig;
use super::task::{RenderResult, RenderTask, TaskControl, interrupt};
use super::work::RenderWork;
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::fractals::Fractal;
use crate::palette::Palette;
use crate::safe_image::SafeImage;
use crate::thread_worker::{CompletionHandler, ThreadWorker};

pub const INITIAL_IMAGE_SIZE: Size<u32> = Size::new(800, 600);
const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));

#[derive(Clone, Debug)]
pub enum Command {
  SetSize { size: Size<u32> },
  Pan { offset: Point<f64> },
  Zoom { center: Point<f64>, delta: f64 },
  ResetView,
  SetFractalSettings { fractal: Fractal },
  SetRenderSettings { max_iterations: u32 },
  SetColorSettings { palette: Palette },
  SetThreadCount { thread_count: usize },
  SetRenderIndicator { enabled: bool },
}

#[derive(Debug)]
pub enum Message {
  Render { command: Command },
  WorkerAvailable { worker: ThreadWorker<RenderTask>, result: RenderResult },
  Pause,
}

pub struct Renderer {
  config: RenderConfig,
  shared_config: Arc<Mutex<RenderConfig>>,
  image: Arc<Mutex<Arc<SafeImage>>>,
  render_state: Arc<AtomicU64>,
  cartesian_space: CartesianSpace,
  receiver: mpsc::Receiver<Message>,
  available_workers: Vec<ThreadWorker<RenderTask>>,
  active_tasks: HashMap<usize, TaskControl>,
}

impl Renderer {
  pub fn new(
    config: RenderConfig,
    shared_config: Arc<Mutex<RenderConfig>>,
    image: Arc<Mutex<Arc<SafeImage>>>,
    render_state: Arc<AtomicU64>,
    sender: &mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
  ) -> Self {
    let mut available_workers = Vec::with_capacity(config.max_threads());

    for i in 0..config.max_threads() {
      let completion_handler = WorkerCompletionHandler { sender: sender.clone() };
      let worker = ThreadWorker::spawn(i, completion_handler).expect("failed to spawn ThreadWorker");
      available_workers.push(worker);
    }

    let cartesian_space = CartesianSpace::new(INITIAL_IMAGE_SIZE, INITIAL_BOUNDS);

    Self {
      config,
      shared_config,
      image,
      render_state,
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
        Message::WorkerAvailable { worker, result } => self.handle_worker_result(worker, result),
        Message::Pause => self.process_request(None),
      }
    }
  }

  fn handle_worker_result(&mut self, worker: ThreadWorker<RenderTask>, result: RenderResult) {
    match result {
      RenderResult::Split { left_work, right_work } => {
        self.start_worker(&worker, left_work);

        if let Some(right_work) = right_work {
          assert!(self.active_tasks.len() < self.config.thread_count(), "split exceeded configured thread_count");
          let other_worker = self.available_workers.pop().expect("no available worker for split right_work");
          self.start_worker(&other_worker, right_work);
        }

        self.schedule_splits();
      }
      RenderResult::Complete => {
        let _ = self.active_tasks.remove(&worker.id());
        self.available_workers.push(worker);
        if self.active_tasks.is_empty() {
          self.mark_render_idle();
        } else {
          self.schedule_splits();
        }
      }
      RenderResult::Cancelled => unreachable!("Cancelled results only occur in wait_for_workers"),
    }
  }

  fn schedule_splits(&self) {
    let mut splits_in_flight =
      self.active_tasks.values().filter(|task| task.interrupt_flag.load(Ordering::Relaxed) == interrupt::SPLIT).count();

    while self.active_tasks.len() + splits_in_flight < self.config.thread_count() {
      let Some(slowest_task) = self
        .active_tasks
        .values()
        .filter(|task| task.interrupt_flag.load(Ordering::Relaxed) == interrupt::NONE)
        .max_by_key(|task| task.samples_remaining.load(Ordering::Relaxed))
      else {
        break;
      };
      // It doesn't matter if the work completes before the task is interrupted because we recreate the flag in start_worker
      slowest_task.interrupt_flag.store(interrupt::SPLIT, Ordering::SeqCst);
      splits_in_flight += 1;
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

    self.shared_config.lock().expect("failed to lock render config").clone_from(&self.config);

    if should_render {
      self.render();
    } else {
      self.mark_render_idle();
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
      Command::ResetView => self.cartesian_space.set_bounds(INITIAL_BOUNDS),
      Command::SetFractalSettings { fractal } => self.config.fractal = fractal,
      Command::SetRenderSettings { max_iterations } => self.config.max_iterations = max_iterations,
      Command::SetColorSettings { palette } => self.config.palette = Arc::new(palette),
      Command::SetThreadCount { thread_count } => self.config.set_thread_count(thread_count),
      Command::SetRenderIndicator { enabled } => self.config.render_indicator = enabled,
    }
  }

  /// Blocks until all workers are available, collecting any other messages received in the meantime.
  fn wait_for_workers(&mut self) -> Vec<Message> {
    let mut messages = Vec::new();
    while self.available_workers.len() < self.config.max_threads() {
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
    self.mark_render_active();
    let mut sub_images = vec![self.image.lock().expect("failed to lock image buffer").as_view()];

    // Keep splitting the largest image until there is an image for each active thread.
    while sub_images.len() < self.config.thread_count() {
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

    for sub_image in sub_images {
      let worker = self.available_workers.pop().expect("no available worker");
      self.start_worker(&worker, RenderWork::new(sub_image, Point::new(0, 0), 0));
    }
  }

  fn start_worker(&mut self, worker: &ThreadWorker<RenderTask>, work: RenderWork) {
    let control = TaskControl::new(work.count_remaining_samples());
    let task =
      RenderTask { config: self.config.clone(), work, cartesian_space: self.cartesian_space, control: control.clone() };

    worker.work_on(task).expect("failed to work on task");
    let _ = self.active_tasks.insert(worker.id(), control);
  }

  /// Odd `render_state` values indicate an active render; even values indicate a completed/idle state.
  fn mark_render_active(&self) {
    let current = self.render_state.load(Ordering::Relaxed);
    let next_odd = if current.is_multiple_of(2) { current + 1 } else { current + 2 };
    self.render_state.store(next_odd, Ordering::Release);
  }

  fn mark_render_idle(&self) {
    let current = self.render_state.load(Ordering::Relaxed);
    if !current.is_multiple_of(2) {
      self.render_state.store(current + 1, Ordering::Release);
    }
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

  fn test_renderer(max_threads: usize, thread_count: usize) -> Renderer {
    let (sender, receiver) = mpsc::channel();
    let image = Arc::new(Mutex::new(Arc::new(SafeImage::new(Size::new(16, 16)))));
    let mut config = RenderConfig::new(max_threads);
    config.set_thread_count(thread_count);
    let shared_config = Arc::new(Mutex::new(config.clone()));
    let render_state = Arc::new(AtomicU64::new(0));
    Renderer::new(config, shared_config, image, render_state, &sender, receiver)
  }

  #[test]
  fn test_thread_count_clamping() {
    let mut renderer = test_renderer(4, 3);

    assert_eq!(renderer.config.max_threads(), 4);
    assert_eq!(renderer.config.thread_count(), 3);

    renderer.apply_command(Command::SetThreadCount { thread_count: 2 });
    assert_eq!(renderer.config.thread_count(), 2);

    renderer.apply_command(Command::SetThreadCount { thread_count: 0 });
    assert_eq!(renderer.config.thread_count(), 1);

    renderer.apply_command(Command::SetThreadCount { thread_count: 99 });
    assert_eq!(renderer.config.thread_count(), 4);
  }

  #[test]
  fn test_schedule_splits_skips_already_splitting_tasks_and_respects_thread_cap() {
    let mut renderer = test_renderer(4, 4);

    let control_0 = TaskControl::new(1_000);
    let control_1 = TaskControl::new(500);
    let _ = renderer.active_tasks.insert(0, control_0.clone());
    let _ = renderer.active_tasks.insert(1, control_1.clone());

    renderer.schedule_splits();
    assert_eq!(control_0.interrupt_flag.load(Ordering::Relaxed), interrupt::SPLIT);
    assert_eq!(control_1.interrupt_flag.load(Ordering::Relaxed), interrupt::SPLIT);

    let control_2 = TaskControl::new(9_000);
    let _ = renderer.active_tasks.insert(2, control_2.clone());
    renderer.schedule_splits();
    assert_eq!(control_2.interrupt_flag.load(Ordering::Relaxed), interrupt::NONE);
  }

  #[test]
  fn test_render_state_transitions_between_odd_active_and_even_idle() {
    let renderer = test_renderer(2, 2);
    assert_eq!(renderer.render_state.load(Ordering::Relaxed), 0);

    renderer.mark_render_active();
    assert_eq!(renderer.render_state.load(Ordering::Relaxed), 1);

    renderer.mark_render_active();
    assert_eq!(renderer.render_state.load(Ordering::Relaxed), 3);

    renderer.mark_render_idle();
    assert_eq!(renderer.render_state.load(Ordering::Relaxed), 4);

    renderer.mark_render_idle();
    assert_eq!(renderer.render_state.load(Ordering::Relaxed), 4);
  }
}
