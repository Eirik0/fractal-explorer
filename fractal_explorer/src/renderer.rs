use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::palette::Rgb;
use crate::safe_image::{SafeImage, SafeImageView};
use crate::thread_worker::ThreadWorker;
use crate::{fractals, palette};

const WORKER_COUNT: usize = 16;
const MAX_ITERATIONS: u32 = 100_000;

pub struct Renderer {
  image: Mutex<Arc<SafeImage>>,
  cartesian_space: Mutex<CartesianSpace>,
  available_workers: Arc<Mutex<Vec<ThreadWorker>>>,
  worker_monitor: Arc<Condvar>,
  is_interrupted: Arc<AtomicBool>,
}

impl Renderer {
  pub fn spawn() -> Self {
    let available_workers = Arc::new(Mutex::new(Vec::with_capacity(WORKER_COUNT)));
    let worker_monitor = Arc::new(Condvar::new());

    for i in 0..WORKER_COUNT {
      let workers_clone = available_workers.clone();
      let monitor_clone = worker_monitor.clone();

      let worker = ThreadWorker::spawn(format!("Worker {i}"), move |worker| {
        workers_clone.lock().expect("failed to lock workers mutex").push(worker.clone());
        monitor_clone.notify_all();
      })
      .expect("failed to spawn ThreadWorker");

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

      worker
        .work_on(move || {
          render_fractal(&sub_image, &cartesian_space, MAX_ITERATIONS, &is_interrupted);
        })
        .expect("failed to work on task");
    }
  }
}

#[derive(Clone, Copy, Debug)]
enum SamplingMode {
  Subsample { step: u32 },
  Normal,
  Supersample { factor: u32 },
}

pub fn render_fractal(image: &SafeImageView, cs: &CartesianSpace, max_iterations: u32, is_interrupted: &AtomicBool) {
  let Rect { origin: Point { x: x0, y: y0 }, size: Size { width, height } } = image.bounds();

  let sampling_modes = [
    SamplingMode::Subsample { step: 64 },
    SamplingMode::Subsample { step: 32 },
    SamplingMode::Subsample { step: 16 },
    SamplingMode::Subsample { step: 8 },
    SamplingMode::Subsample { step: 4 },
    SamplingMode::Subsample { step: 2 },
    SamplingMode::Normal,
    SamplingMode::Supersample { factor: 2 },
    SamplingMode::Supersample { factor: 4 },
    SamplingMode::Supersample { factor: 16 },
  ];

  for mode in sampling_modes {
    let step = if let SamplingMode::Subsample { step } = mode { step } else { 1 };

    for y in (0..height).step_by(step as usize) {
      for x in (0..width).step_by(step as usize) {
        if is_interrupted.load(Ordering::Relaxed) {
          return;
        }

        let fx = f64::from(x0 + x);
        let fy = f64::from(y0 + y);

        let color = match mode {
          SamplingMode::Subsample { .. } | SamplingMode::Normal => {
            let half_step = f64::from(step) / 2.0;
            let point = Point::new(cs.transform_x(fx + half_step), cs.transform_y(fy + half_step));
            let iterations = fractals::mandelbrot_escape_time(point, max_iterations);
            palette::get_color(iterations, max_iterations)
          }
          SamplingMode::Supersample { factor } => match factor {
            2 => supersample_pixel::<2, 4>(cs, fx, fy, max_iterations),
            4 => supersample_pixel::<4, 16>(cs, fx, fy, max_iterations),
            16 => supersample_pixel::<16, 256>(cs, fx, fy, max_iterations),
            _ => unimplemented!("Supersampling factor {factor} is not supported"),
          },
        };

        if step == 1 {
          image.set_pixel(Point::new(x, y), color);
        } else {
          image.fill_rect(Rect::new(Point::new(x, y), Size::new(step, step)), color);
        }
      }
    }
  }
}

#[allow(clippy::cast_precision_loss)]
fn supersample_pixel<const FACTOR: usize, const LEN: usize>(cs: &CartesianSpace, x: f64, y: f64, max_iterations: u32) -> Rgb {
  let step = 1.0 / (FACTOR as f64);
  let half_step = step / 2.0;
  let mut iterations = [0; LEN];
  for sy in 0..FACTOR {
    let cy = cs.transform_y((sy as f64).mul_add(step, y + half_step));
    for sx in 0..FACTOR {
      let cx = cs.transform_x((sx as f64).mul_add(step, x + half_step));
      iterations[sy * FACTOR + sx] = fractals::mandelbrot_escape_time(Point::new(cx, cy), max_iterations);
    }
  }
  palette::get_average_color(&iterations, max_iterations)
}
