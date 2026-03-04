mod task;
// TODO: move and rename this file

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use self::task::{RenderPass, RenderResult, RenderTask, RenderWork};
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::safe_image::SafeImage;
use crate::thread_worker::{CompletionHandler, ThreadWorker};

const WORKER_COUNT: usize = 48;

const INITIAL_IMAGE_SIZE: Size<u32> = Size::new(800, 600);
const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));

const MAX_ITERATIONS: u32 = 100_000;

pub const RENDER_PASS_COUNT: usize = 9;
const RENDER_PASSES: [RenderPass; RENDER_PASS_COUNT] = [
  RenderPass::Subsample { step: 64 },
  RenderPass::Subsample { step: 16 },
  RenderPass::Subsample { step: 4 },
  RenderPass::Subsample { step: 2 },
  RenderPass::Normal,
  RenderPass::Supersample { factor: 2 },
  RenderPass::Supersample { factor: 4 },
  RenderPass::Supersample { factor: 8 },
  RenderPass::Supersample { factor: 16 },
];

#[derive(Debug, Clone, Copy)]
enum Command {
  SetSize { size: Size<u32> },
  Pan { offset: Point<f64> },
  Zoom { center: Point<f64>, delta: f64 },
}

#[derive(Debug)]
enum Message {
  Render { command: Command },
  WorkerAvailable { worker: ThreadWorker<RenderTask>, result: RenderResult },
  Pause,
}

pub struct RenderHandle {
  image: Arc<Mutex<Arc<SafeImage>>>,
  sender: mpsc::Sender<Message>,
}

impl RenderHandle {
  pub fn new() -> Self {
    let (sender, receiver) = mpsc::channel();
    let image = Arc::new(Mutex::new(Arc::new(SafeImage::new(INITIAL_IMAGE_SIZE))));

    let image_clone = image.clone();
    let sender_clone = sender.clone();

    thread::spawn(move || {
      let mut renderer = Renderer::new(image_clone, &sender_clone, receiver);
      renderer.run();
    });

    Self { image, sender }
  }

  pub fn image(&self) -> Arc<SafeImage> {
    self.image.lock().expect("failed to lock image buffer").clone()
  }

  pub fn pause(&self) {
    self.sender.send(Message::Pause).expect("failed to send pause command");
  }

  pub fn set_size(&self, size: Size<u32>) {
    self.send_render_command(Command::SetSize { size });
  }

  pub fn pan(&self, offset: Point<f64>) {
    self.send_render_command(Command::Pan { offset });
  }

  pub fn zoom(&self, center: Point<f64>, delta: f64) {
    self.send_render_command(Command::Zoom { center, delta });
  }

  fn send_render_command(&self, command: Command) {
    self.sender.send(Message::Render { command }).expect("failed to send render command");
  }
}

struct WorkerControl {
  worker: ThreadWorker<RenderTask>,
  is_interrupted: Arc<AtomicBool>,
  samples_computed: Arc<AtomicU64>,
  total_samples: u64,
}

struct Renderer {
  image: Arc<Mutex<Arc<SafeImage>>>,
  cartesian_space: CartesianSpace,
  receiver: mpsc::Receiver<Message>,
  available_workers: Vec<ThreadWorker<RenderTask>>,
  active_tasks: Vec<WorkerControl>,
}

impl Renderer {
  fn new(image: Arc<Mutex<Arc<SafeImage>>>, sender: &mpsc::Sender<Message>, receiver: mpsc::Receiver<Message>) -> Self {
    let mut available_workers = Vec::with_capacity(WORKER_COUNT);

    for i in 0..WORKER_COUNT {
      let completion_handler = WorkerCompletionHandler { sender: sender.clone() };
      let worker = ThreadWorker::spawn(i, completion_handler).expect("failed to spawn ThreadWorker");
      available_workers.push(worker);
    }

    let cartesian_space = CartesianSpace::new(INITIAL_IMAGE_SIZE, INITIAL_BOUNDS);

    Self { image, cartesian_space, receiver, available_workers, active_tasks: Vec::new() }
  }

  fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      match message {
        Message::Render { command } => self.process_request(Some(command)),
        Message::WorkerAvailable { worker, result } => self.handle_worker_result(worker, &result),
        Message::Pause => self.process_request(None),
      }
    }
  }

  fn handle_worker_result(&mut self, worker: ThreadWorker<RenderTask>, result: &RenderResult) {
    // TODO: only do this in the complete case
    if let Some(index) = self.active_tasks.iter().position(|t| t.worker.id() == worker.id()) {
      self.active_tasks.remove(index);
    }

    match result {
      RenderResult::Partial(work) => {
        let (left_work, right_work) = work.split();

        let task = Self::start_worker(worker, left_work, self.cartesian_space);
        self.active_tasks.push(task);

        if let Some(right_work) = right_work
          && let Some(other_worker) = self.available_workers.pop()
        {
          let task = Self::start_worker(other_worker, right_work, self.cartesian_space);
          self.active_tasks.push(task);
        }
      }
      RenderResult::Complete => {
        self.interrupt_slowest_task();
        self.available_workers.push(worker);
      }
    }
  }

  fn interrupt_slowest_task(&self) {
    if let Some(slowest_task) = self.active_tasks.iter().max_by_key(|task| {
      // TODO: this could be more efficient, i.e., subtract from the total samples in the render task
      let computed = task.samples_computed.load(Ordering::Relaxed);
      task.total_samples.saturating_sub(computed)
    }) {
      // It doesn't matter if the work completes before the task is interrupted because we recreate the flag in start_work
      slowest_task.is_interrupted.store(true, Ordering::SeqCst);
    }
  }

  fn process_request(&mut self, initial_command: Option<Command>) {
    for task in &self.active_tasks {
      task.is_interrupted.store(true, Ordering::SeqCst);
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
    }
  }

  /// Blocks until all workers are available, collecting any other messages received in the meantime.
  fn wait_for_workers(&mut self) -> Vec<Message> {
    let mut messages = Vec::new();
    while self.available_workers.len() < WORKER_COUNT {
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

    // Keep splitting the largest image until there is an image for each worker.
    while sub_images.len() < WORKER_COUNT {
      let (index, _) =
        sub_images.iter().enumerate().max_by_key(|(_, img)| img.bounds().size.area()).expect("images vector is empty");
      let image = sub_images.remove(index);
      let (left, right) = if image.is_landscape() { image.split_vertically() } else { image.split_horizontally() };
      sub_images.push(left);
      sub_images.push(right);
    }

    for (worker, sub_image) in self.available_workers.drain(..).zip(sub_images) {
      let work = RenderWork::new(sub_image, Point::new(0, 0), 0);
      let task = Self::start_worker(worker, work, self.cartesian_space);
      // TODO: push active_tasks in start_worker method?
      self.active_tasks.push(task);
    }
  }

  fn start_worker(worker: ThreadWorker<RenderTask>, work: RenderWork, cartesian_space: CartesianSpace) -> WorkerControl {
    let is_interrupted = Arc::new(AtomicBool::new(false));
    let samples_computed = Arc::new(AtomicU64::new(0));

    let bounds = work.image.bounds();
    // TODO: rethink total samples
    let total_samples =
      RENDER_PASSES[work.pass_index..].iter().map(|pass| pass.sample_count(bounds.size.width, bounds.size.height)).sum();

    let task = RenderTask {
      work,
      cartesian_space,
      passes: RENDER_PASSES,
      max_iterations: MAX_ITERATIONS,
      is_interrupted: is_interrupted.clone(),
      samples_computed: samples_computed.clone(),
    };
    worker.work_on(task).expect("failed to work on task");

    WorkerControl { worker, is_interrupted, samples_computed, total_samples }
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
