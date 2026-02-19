use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::cartesian_space::CartesianSpace;
use crate::safe_image::{SafeImage, SafeImageView};
use crate::thread_worker::ThreadWorker;

const WORKER_COUNT: usize = 4;

pub struct Renderer {
  image: Mutex<SafeImage>,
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

    let (image_width, image_height) = (800, 600);
    let (x, y, width, height) = (-2.0, -2.0, 4.0, 4.0);
    let cartesian_space = CartesianSpace::new(image_width, image_height, x, y, width, height);

    Self {
      image: Mutex::new(SafeImage::new(image_width, image_height)),
      cartesian_space: Mutex::new(cartesian_space),
      available_workers,
      worker_monitor,
      is_interrupted: Arc::new(AtomicBool::new(false)),
    }
  }

  pub fn image(&self) -> SafeImage {
    self.image.lock().expect("failed to lock image buffer").clone()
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

    let buffer_size = (cartesian_space.image_width() * cartesian_space.image_height()) as usize;
    let mut sub_images = {
      let mut guard = self.image.lock().expect("failed to lock image buffer");
      if guard.buffer().len() != buffer_size {
        *guard = SafeImage::new(cartesian_space.image_width(), cartesian_space.image_height());
      }
      vec![guard.as_view()]
    };

    // Keep splitting the largest image until there is an image for each worker.
    while sub_images.len() < WORKER_COUNT {
      let (index, _) =
        sub_images.iter().enumerate().max_by_key(|(_, img)| img.width() * img.height()).expect("images vector is empty");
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
          render_fractal(&sub_image, &cartesian_space, 100, &is_interrupted);
        })
        .expect("failed to work on task");
    }
  }

  pub fn interrupt(&self) {
    self.is_interrupted.store(true, Ordering::SeqCst);
  }

  pub fn set_size(&self, width: u32, height: u32) {
    self.interrupt();
    {
      let mut cs = self.cartesian_space.lock().expect("failed to lock cartesian space");
      cs.set_image_size(width, height);
    }
    self.render();
  }

  pub fn zoom(&self, x: f64, y: f64, delta: f64) {
    self.interrupt();
    {
      let mut cs = self.cartesian_space.lock().expect("failed to lock cartesian space");
      // TODO take into account delta?
      let zoom_factor = if delta > 0.0 { -0.05 } else { 0.05 };
      cs.zoom(x, y, zoom_factor);
    }
    self.render();
  }
}

fn render_fractal(image: &SafeImageView, cs: &CartesianSpace, mut max_iterations: u32, is_interrupted: &AtomicBool) {
  let width = image.width();
  let height = image.height();

  while !is_interrupted.load(Ordering::Relaxed) {
    for y in 0..height {
      if is_interrupted.load(Ordering::Relaxed) {
        break;
      }
      let cy = cs.get_y(f64::from(image.y() + y));
      for x in 0..width {
        let cx = cs.get_x(f64::from(image.x() + x));
        let i = count_mandelbrot_iterations(cx, cy, max_iterations);
        let (r, g, b) = get_color(i, max_iterations);
        image.set(x, y, r, g, b);
      }
    }
    max_iterations += 100;
  }
}

const fn count_mandelbrot_iterations(cx: f64, cy: f64, max_iterations: u32) -> u32 {
  let mut zx = cx;
  let mut zy = cy;
  let mut i = 0;

  while zx * zx + zy * zy < 4.0 && i < max_iterations {
    let temp = zx * zx - zy * zy + cx;
    zy = 2.0 * zx * zy + cy;
    zx = temp;
    i += 1;
  }

  i
}

#[allow(clippy::cast_possible_truncation)]
const fn get_color(i: u32, max_iterations: u32) -> (u8, u8, u8) {
  if i == max_iterations {
    (0, 0, 0)
  } else {
    // A simple RGB gradient function
    let r = (i * 2) as u8;
    let g = (i * 5) as u8;
    let b = (i * 13) as u8;
    (r, g, b)
  }
}
