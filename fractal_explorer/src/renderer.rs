use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};

use crate::cartesian_space::CartesianSpace;
use crate::thread_worker::ThreadWorker;

const WORKER_COUNT: usize = 1;

pub type ImageBuffer = Arc<Vec<AtomicU32>>;

#[derive(Clone)]
pub struct Renderer {
  image_buffer: Arc<RwLock<ImageBuffer>>,
  cartesian_space: Arc<RwLock<CartesianSpace>>,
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
    let (x0, y0) = (-2.0, -2.0);
    let (width, height) = (4.0, 4.0);
    let cartesian_space = CartesianSpace::new(image_width, image_height, x0, y0, width, height);

    Self {
      image_buffer: Arc::new(RwLock::new(Arc::new(Vec::new()))),
      cartesian_space: Arc::new(RwLock::new(cartesian_space)),
      available_workers,
      worker_monitor,
      is_interrupted: Arc::new(AtomicBool::new(false)),
    }
  }

  pub fn image_buffer(&self) -> ImageBuffer {
    self.image_buffer.read().expect("failed to lock image buffer").clone()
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

    let cartesian_space = {
      let cs = self.cartesian_space.read().expect("failed to lock cartesian space");
      cs.clone()
    };

    let buffer_size = (cartesian_space.image_width() * cartesian_space.image_height()) as usize;
    let buffer = {
      let mut guard = self.image_buffer.write().expect("failed to lock image buffer");
      if guard.len() != buffer_size {
        *guard = Arc::new((0..buffer_size).map(|_| AtomicU32::new(0)).collect());
      }
      guard.clone()
    };

    self.is_interrupted.store(false, Ordering::SeqCst);

    for worker in workers {
      let buffer = buffer.clone();
      let cartesian_space = cartesian_space.clone();
      let max_iterations = 100;
      let is_interrupted = self.is_interrupted.clone();
      worker
        .work_on(move || {
          render_fractal(&buffer, &cartesian_space, max_iterations, &is_interrupted);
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
      let mut cs = self.cartesian_space.write().expect("failed to lock cartesian space");
      cs.set_size(width, height);
    }
    self.render();
  }

  pub fn zoom(&self, x: f64, y: f64, delta: f64) {
    self.interrupt();
    {
      let mut cs = self.cartesian_space.write().expect("failed to lock cartesian space");
      let percent = if delta > 0.0 { -0.05 } else { 0.05 };
      cs.zoom_at(percent, x, y);
    }
    self.render();
  }
}

fn render_fractal(image_buffer: &[AtomicU32], cs: &CartesianSpace, mut max_iterations: u32, is_interrupted: &AtomicBool) {
  let width = cs.image_width();
  let height = cs.image_height();

  while !is_interrupted.load(Ordering::Relaxed) {
    for y in 0..height {
      if is_interrupted.load(Ordering::Relaxed) {
        break;
      }
      let cy = cs.get_y(f64::from(y));
      for x in 0..width {
        let cx = cs.get_x(f64::from(x));

        let i = count_mandelbrot_iterations(cx, cy, max_iterations);
        let (r, g, b) = get_color(i, max_iterations);

        let val: u32 = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16) | (255 << 24);
        let idx = y * width + x;
        image_buffer[idx as usize].store(val, Ordering::Relaxed);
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
