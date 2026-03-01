mod task;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use self::task::{RenderPass, RenderTask};
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::safe_image::SafeImage;
use crate::thread_worker::{CompletionHandler, ThreadWorker};

const WORKER_COUNT: usize = 32;

const INITIAL_IMAGE_SIZE: Size<u32> = Size::new(800, 600);
const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));

const MAX_ITERATIONS: u32 = 100_000;

const RENDER_PASSES: [RenderPass; 9] = [
  RenderPass::Subsample { step: 64 },
  RenderPass::Subsample { step: 16 },
  RenderPass::Subsample { step: 4 },
  RenderPass::Subsample { step: 2 },
  RenderPass::Normal,
  RenderPass::Supersample { factor: 2 },
  RenderPass::Supersample { factor: 4 },
  RenderPass::Supersample { factor: 16 },
  RenderPass::Supersample { factor: 64 },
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
  WorkerAvailable { worker: ThreadWorker<RenderTask> },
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
  is_interrupted: Arc<AtomicBool>,
  // TODO add progress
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
      let worker = ThreadWorker::spawn(format!("Worker {i}"), completion_handler).expect("failed to spawn ThreadWorker");
      available_workers.push(worker);
    }

    let cartesian_space = CartesianSpace::new(INITIAL_IMAGE_SIZE, INITIAL_BOUNDS);

    Self { image, cartesian_space, receiver, available_workers, active_tasks: Vec::new() }
  }

  fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      match message {
        Message::Render { command } => self.process_request(Some(command)),
        Message::WorkerAvailable { worker } => self.available_workers.push(worker),
        Message::Pause => self.process_request(None),
      }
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
        Message::WorkerAvailable { .. } => unreachable!("wait_for_workers should not return WorkerAvailable messages"),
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
      let message = self.receiver.recv().expect("channel disconnected");
      match message {
        Message::WorkerAvailable { worker } => self.available_workers.push(worker),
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
      let (left, right) = image.split();
      sub_images.push(left);
      sub_images.push(right);
    }

    for (worker, sub_image) in self.available_workers.drain(..).zip(sub_images) {
      let is_interrupted = Arc::new(AtomicBool::new(false));

      self.active_tasks.push(WorkerControl { is_interrupted: is_interrupted.clone() });

      let task = RenderTask {
        sub_image,
        cartesian_space: self.cartesian_space,
        max_iterations: MAX_ITERATIONS,
        passes: RENDER_PASSES,
        is_interrupted,
      };
      worker.work_on(task).expect("failed to work on task");
    }
  }
}

#[derive(Debug)]
struct WorkerCompletionHandler {
  sender: mpsc::Sender<Message>,
}

impl CompletionHandler<RenderTask> for WorkerCompletionHandler {
  fn on_complete(&self, worker: &ThreadWorker<RenderTask>) {
    self.sender.send(Message::WorkerAvailable { worker: worker.clone() }).expect("failed to send worker available message");
  }
}
