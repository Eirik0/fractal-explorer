use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

use crate::thread_worker::ThreadWorker;

const WORKER_COUNT: usize = 1;

const FRACTAL_VIEW_WIDTH: f64 = 4.0;
const FRACTAL_VIEW_HEIGHT: f64 = 4.0;
const FRACTAL_CENTER_X: f64 = 0.0;
const FRACTAL_CENTER_Y: f64 = 0.0;

pub type ImageBuffer = Arc<Vec<AtomicU32>>;

#[derive(Clone, Copy)]
pub struct RenderParameters {
  pub width: u32,
  pub height: u32,
  pub max_iterations: u32,
}

#[derive(Clone)]
pub struct Renderer {
  image_buffer: Arc<RwLock<ImageBuffer>>,
  available_workers: Arc<Mutex<Vec<ThreadWorker>>>,
  worker_monitor: Arc<Condvar>,
  is_interrupted: Arc<AtomicBool>,
}

impl Renderer {
  pub fn new() -> Self {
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

    Self {
      image_buffer: Arc::new(RwLock::new(Arc::new(Vec::new()))),
      available_workers,
      worker_monitor,
      is_interrupted: Arc::new(AtomicBool::new(false)),
    }
  }

  pub fn image_buffer(&self) -> ImageBuffer {
    self.image_buffer.read().expect("failed to lock image buffer").clone()
  }

  pub fn render(&self, params: RenderParameters) {
    // After the workers are available, move them to a temp Vec to avoid locking the mutex when assigning work.
    let workers = {
      let mut available_workers = self.available_workers.lock().expect("failed to lock workers mutex");
      while available_workers.len() < WORKER_COUNT {
        available_workers = self.worker_monitor.wait(available_workers).expect("failed to wait for worker notification");
      }
      available_workers.drain(..).collect::<Vec<_>>()
    };

    let buffer_size = (params.width * params.height) as usize;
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
      let is_interrupted = self.is_interrupted.clone();
      worker
        .work_on(move || {
          render_fractal(&buffer, &is_interrupted, params);
        })
        .expect("failed to work on task");
    }
  }

  pub fn interrupt(&self) {
    self.is_interrupted.store(true, Ordering::SeqCst);
  }
}

fn render_fractal(image_buffer: &[AtomicU32], is_interrupted: &AtomicBool, params: RenderParameters) {
  while !is_interrupted.load(Ordering::Relaxed) {
    // Reset buffer to black
    for pixel in image_buffer {
      pixel.store(0, Ordering::Relaxed);
    }

    let width = f64::from(params.width);
    let height = f64::from(params.height);
    let scale = (FRACTAL_VIEW_WIDTH / width).max(FRACTAL_VIEW_HEIGHT / height);
    let x_offset = FRACTAL_CENTER_X - (width * scale / 2.0);
    let y_offset = FRACTAL_CENTER_Y - (height * scale / 2.0);

    for y in 0..params.height {
      if is_interrupted.load(Ordering::Relaxed) {
        break;
      }
      let cy = f64::from(y).mul_add(scale, y_offset);
      for x in 0..params.width {
        let cx = f64::from(x).mul_add(scale, x_offset);

        let i = count_mandelbrot_iterations(cx, cy, params.max_iterations);
        let (r, g, b) = get_color(i, params.max_iterations);

        let val: u32 = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16) | (255 << 24);
        let idx = y * params.width + x;
        image_buffer[idx as usize].store(val, Ordering::Relaxed);
      }

      // Artificial delay so we can watch it happen
      std::thread::sleep(Duration::from_millis(5));
    }

    // Pause before restarting
    for _ in 0..40 {
      if is_interrupted.load(Ordering::Relaxed) {
        break;
      }
      std::thread::sleep(Duration::from_millis(50));
    }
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
