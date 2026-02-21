use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::safe_image::{Rgb, SafeImage, SafeImageView};
use crate::thread_worker::ThreadWorker;

const WORKER_COUNT: usize = 4;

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

    let image_size = Size { width: 800, height: 600 };
    let origin = Point { x: -2.0, y: -2.0 };
    let size = Size { width: 4.0, height: 4.0 };
    let cartesian_space = CartesianSpace::new(image_size, Rect { origin, size });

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
      cs.translate(Point { x: -offset.x, y: -offset.y });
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
          render_fractal(&sub_image, &cartesian_space, 1000, &is_interrupted);
        })
        .expect("failed to work on task");
    }
  }
}

fn render_fractal(image: &SafeImageView, cs: &CartesianSpace, mut max_iterations: u32, is_interrupted: &AtomicBool) {
  let Rect { origin: Point { x: x0, y: y0 }, size: Size { width, height } } = image.bounds();

  while !is_interrupted.load(Ordering::Relaxed) {
    for y in 0..height {
      if is_interrupted.load(Ordering::Relaxed) {
        break;
      }
      let cy = cs.transform_y(f64::from(y0 + y));
      for x in 0..width {
        let cx = cs.transform_x(f64::from(x0 + x));
        let i = count_mandelbrot_iterations(cx, cy, max_iterations);
        let color = get_color(i, max_iterations);
        image.set_color(Point { x, y }, color);
      }
    }
    max_iterations += 1000;
  }
}

const fn count_mandelbrot_iterations(cx: f64, cy: f64, max_iterations: u32) -> u32 {
  // TODO implement period 2 checking
  let mut zx = cx;
  let mut zy = cy;
  let mut i = 0;

  // TODO remove redundant squaring
  while zx * zx + zy * zy < 4.0 && i < max_iterations {
    let temp = zx * zx - zy * zy + cx;
    zy = 2.0 * zx * zy + cy;
    zx = temp;
    i += 1;
  }

  i
}

#[allow(clippy::cast_possible_truncation)]
const fn get_color(i: u32, max_iterations: u32) -> Rgb {
  if i == max_iterations {
    Rgb { r: 0, g: 0, b: 0 }
  } else {
    // A simple RGB gradient function
    let r = (i * 2) as u8;
    let g = (i * 5) as u8;
    let b = (i * 13) as u8;
    Rgb { r, g, b }
  }
}
