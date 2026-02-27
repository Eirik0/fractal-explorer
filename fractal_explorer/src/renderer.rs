use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::palette::Rgb;
use crate::safe_image::{SafeImage, SafeImageView};
use crate::thread_worker::{CompletionHandler, Task, ThreadWorker};
use crate::{fractals, palette};

const WORKER_COUNT: usize = 32;
const MAX_ITERATIONS: u32 = 100_000;

pub struct Renderer {
  image: Mutex<Arc<SafeImage>>,
  cartesian_space: Mutex<CartesianSpace>,
  available_workers: Arc<Mutex<Vec<ThreadWorker<RenderTask>>>>,
  worker_monitor: Arc<Condvar>,
  is_interrupted: Arc<AtomicBool>,
}

impl Renderer {
  pub fn spawn() -> Self {
    let available_workers: Arc<Mutex<Vec<ThreadWorker<RenderTask>>>> = Arc::new(Mutex::new(Vec::with_capacity(WORKER_COUNT)));
    let worker_monitor = Arc::new(Condvar::new());

    for i in 0..WORKER_COUNT {
      let completion_handler =
        WorkerCompletionHandler { available_workers: available_workers.clone(), worker_monitor: worker_monitor.clone() };

      let worker = ThreadWorker::spawn(format!("Worker {i}"), completion_handler).expect("failed to spawn ThreadWorker");

      available_workers.lock().expect("failed to lock workers mutex").push(worker);
    }

    let image_size = Size::new(800, 600);
    let bounds = Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0));
    let cartesian_space = CartesianSpace::new(image_size, bounds);

    Self {
      image: Mutex::new(Arc::new(SafeImage::new(image_size))),
      cartesian_space: Mutex::new(cartesian_space),
      available_workers,
      worker_monitor,
      is_interrupted: Arc::new(AtomicBool::new(false)),
    }
  }

  pub fn image(&self) -> Arc<SafeImage> {
    self.image.lock().expect("failed to lock image buffer").clone()
  }

  pub fn interrupt(&self) {
    self.is_interrupted.store(true, Ordering::SeqCst);
  }

  pub fn set_size(&self, size: Size<u32>) {
    self.interrupt();
    {
      let mut cs = self.cartesian_space.lock().expect("failed to lock cartesian space");
      cs.set_image_size(size);
    }
    self.render();
  }

  pub fn pan(&self, offset: Point<f64>) {
    self.interrupt();
    {
      let mut cs = self.cartesian_space.lock().expect("failed to lock cartesian space");
      cs.translate(Point::new(-offset.x, -offset.y));
    }
    self.render();
  }

  pub fn zoom(&self, center: Point<f64>, delta: f64) {
    self.interrupt();
    {
      let mut cs = self.cartesian_space.lock().expect("failed to lock cartesian space");
      // A delta of 100 is typical for scrolling down. Negating ensures that scrolling up zooms in.
      let zoom_factor = -delta * 0.001;
      cs.zoom(center, zoom_factor);
    }
    self.render();
  }

  fn render(&self) {
    // After the workers are available, move them to a temp Vec to avoid locking the mutex when assigning work.
    let workers = {
      let mut available_workers = self.available_workers.lock().expect("failed to lock workers mutex");
      while available_workers.len() < WORKER_COUNT {
        available_workers = self.worker_monitor.wait(available_workers).expect("failed to wait for worker notification");
      }
      available_workers.drain(..).collect::<Vec<_>>()
    };

    let cartesian_space = *self.cartesian_space.lock().expect("failed to lock cartesian space");

    let view = {
      let mut guard = self.image.lock().expect("failed to lock image buffer");
      if guard.size() != cartesian_space.image_size() {
        *guard = Arc::new(SafeImage::new(cartesian_space.image_size()));
      }
      guard.as_view()
    };
    let mut sub_images = vec![view];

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

    for (worker, sub_image) in workers.into_iter().zip(sub_images) {
      let is_interrupted = self.is_interrupted.clone();

      let max_iterations = MAX_ITERATIONS;
      let task = RenderTask { sub_image, cartesian_space, max_iterations, is_interrupted };

      worker.work_on(task).expect("failed to work on task");
    }
  }
}

#[derive(Debug)]
struct WorkerCompletionHandler {
  available_workers: Arc<Mutex<Vec<ThreadWorker<RenderTask>>>>,
  worker_monitor: Arc<Condvar>,
}

impl CompletionHandler<RenderTask> for WorkerCompletionHandler {
  fn on_complete(&self, worker: &ThreadWorker<RenderTask>) {
    self.available_workers.lock().expect("failed to lock workers mutex").push(worker.clone());
    self.worker_monitor.notify_all();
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
