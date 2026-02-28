use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::palette::Rgb;
use crate::safe_image::{SafeImage, SafeImageView};
use crate::thread_worker::{CompletionHandler, Task, ThreadWorker};
use crate::{fractals, palette};

const WORKER_COUNT: usize = 32;

const INITIAL_IMAGE_SIZE: Size<u32> = Size::new(800, 600);
const INITIAL_BOUNDS: Rect<f64> = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));

const MAX_ITERATIONS: u32 = 100_000;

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
  pub fn spawn() -> Self {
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

struct Renderer {
  image: Arc<Mutex<Arc<SafeImage>>>,
  cartesian_space: CartesianSpace,
  receiver: mpsc::Receiver<Message>,
  available_workers: Vec<ThreadWorker<RenderTask>>,
  is_interrupted: Arc<AtomicBool>,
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
    let is_interrupted = Arc::new(AtomicBool::new(false));

    Self { image, cartesian_space, receiver, available_workers, is_interrupted }
  }

  fn run(&mut self) {
    while let Ok(message) = self.receiver.recv() {
      self.handle_message(message);
    }
  }

  fn handle_message(&mut self, message: Message) {
    match message {
      Message::Render { command } => self.handle_render_command(command),
      Message::WorkerAvailable { worker } => self.available_workers.push(worker),
      // TODO pause should wait for workers to be come available somehow
      Message::Pause => self.is_interrupted.store(true, Ordering::SeqCst),
    }
  }

  fn handle_render_command(&mut self, command: Command) {
    self.is_interrupted.store(true, Ordering::SeqCst);
    let messages = self.wait_for_workers();

    self.apply_command(command);

    let mut should_render = true;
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

    self.is_interrupted.store(false, Ordering::SeqCst);

    for (worker, sub_image) in self.available_workers.drain(..).zip(sub_images) {
      let task = RenderTask {
        sub_image,
        cartesian_space: self.cartesian_space,
        max_iterations: MAX_ITERATIONS,
        is_interrupted: self.is_interrupted.clone(),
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

#[derive(Debug)]
struct RenderTask {
  sub_image: SafeImageView,
  cartesian_space: CartesianSpace,
  max_iterations: u32,
  is_interrupted: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug)]
enum RenderPass {
  Subsample { step: u32 },
  Normal,
  Supersample { factor: u32 },
}

impl Task for RenderTask {
  fn run(self) {
    self.render();
  }
}

impl RenderTask {
  fn render(&self) {
    let Rect { origin: Point { x: x0, y: y0 }, size: Size { width, height } } = self.sub_image.bounds();

    let passes = [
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

    for pass in passes {
      let step = if let RenderPass::Subsample { step } = pass { step } else { 1 };
      let half_step = f64::from(step) / 2.0;
      for y in (0..height).step_by(step as usize) {
        let image_y = f64::from(y0 + y);
        for x in (0..width).step_by(step as usize) {
          if self.is_interrupted.load(Ordering::Relaxed) {
            return;
          }

          // TODO: Temporary render indicator (keep for now)
          let Rgb { r, g, b } = self.sub_image.get_pixel(Point::new(x, y));
          let temp_color = Rgb::new(g.wrapping_add(27), b.wrapping_add(37), r.wrapping_add(47));
          self.sub_image.fill_rect(Rect::new(Point::new(x, y), Size::new(4, 1)), temp_color);

          let image_x = f64::from(x0 + x);
          let color = match pass {
            RenderPass::Subsample { .. } | RenderPass::Normal => {
              let point = Point::new(
                self.cartesian_space.transform_x(image_x + half_step),
                self.cartesian_space.transform_y(image_y + half_step),
              );
              let iterations = fractals::mandelbrot_escape_time(point, self.max_iterations);
              palette::get_color(iterations, self.max_iterations)
            }
            RenderPass::Supersample { factor } => match self.supersample_pixel(Point::new(image_x, image_y), factor) {
              Some(color) => color,
              None => return,
            },
          };

          if step == 1 {
            self.sub_image.set_pixel(Point::new(x, y), color);
          } else {
            self.sub_image.fill_rect(Rect::new(Point::new(x, y), Size::new(step, step)), color);
          }
        }
      }
    }
  }

  /// Returns the average color at `point`, or `None` if interrupted.
  #[allow(clippy::cast_possible_truncation)]
  fn supersample_pixel(&self, point: Point<f64>, factor: u32) -> Option<Rgb> {
    let step = 1.0 / f64::from(factor);
    let half_step = step / 2.0;
    let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);

    for sub_y in 0..factor {
      let cy = self.cartesian_space.transform_y(f64::from(sub_y).mul_add(step, point.y + half_step));
      for sub_x in 0..factor {
        if self.is_interrupted.load(Ordering::Relaxed) {
          return None;
        }

        let cx = self.cartesian_space.transform_x(f64::from(sub_x).mul_add(step, point.x + half_step));
        let iterations = fractals::mandelbrot_escape_time(Point::new(cx, cy), self.max_iterations);
        let color = palette::get_color(iterations, self.max_iterations);
        (r_sum, g_sum, b_sum) = (r_sum + u32::from(color.r), g_sum + u32::from(color.g), b_sum + u32::from(color.b));
      }
    }

    let count = factor * factor;
    Some(Rgb::new((r_sum / count) as u8, (g_sum / count) as u8, (b_sum / count) as u8))
  }
}
