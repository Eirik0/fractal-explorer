use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::thread_worker::ThreadWorker;

const WIDTH: u32 = 800;
const HEIGHT: u32 = 600;
const MAX_ITERATIONS: u32 = 100;

pub type ImageBuffer = Arc<Vec<AtomicU32>>;

pub struct Renderer {
  buffer: ImageBuffer,
  thread_worker: Mutex<ThreadWorker>,
  is_interrupted: Arc<AtomicBool>,
}

impl Renderer {
  pub fn new() -> Self {
    Self {
      buffer: Arc::new((0..WIDTH * HEIGHT).map(|_| AtomicU32::new(0)).collect()),
      thread_worker: Mutex::new(ThreadWorker::new("Worker".into(), || {})),
      is_interrupted: Arc::new(AtomicBool::new(false)),
    }
  }

  pub const fn buffer(&self) -> &ImageBuffer {
    &self.buffer
  }

  pub fn render(&self) {
    self.is_interrupted.store(false, Ordering::SeqCst);
    // TODO: we should wait for the worker to become available again.
    let buffer = self.buffer.clone();
    let is_interrupted = self.is_interrupted.clone();
    if let Ok(thread_worker) = self.thread_worker.lock() {
      thread_worker.work_on(move || {
        render_fractal(&buffer, &is_interrupted);
      });
    }
  }

  pub fn interrupt(&self) {
    self.is_interrupted.store(true, Ordering::SeqCst);
  }
}

fn render_fractal(buffer: &ImageBuffer, is_interrupted: &Arc<AtomicBool>) {
  while !is_interrupted.load(Ordering::Relaxed) {
    // Reset buffer to black
    for pixel in buffer.iter() {
      pixel.store(0, Ordering::Relaxed);
    }

    for y in 0..HEIGHT {
      if is_interrupted.load(Ordering::Relaxed) {
        break;
      }
      for x in 0..WIDTH {
        let cx = (f64::from(x) / f64::from(WIDTH)).mul_add(3.5, -2.5);
        let cy = (f64::from(y) / f64::from(HEIGHT)).mul_add(2.0, -1.0);

        let i = count_mandelbrot_iterations(cx, cy);
        let (r, g, b) = get_color(i);

        let val: u32 = u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16) | (255 << 24);
        let idx = y * WIDTH + x;
        buffer[idx as usize].store(val, Ordering::Relaxed);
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

const fn count_mandelbrot_iterations(cx: f64, cy: f64) -> u32 {
  let mut zx = cx;
  let mut zy = cy;
  let mut i = 0;

  while zx * zx + zy * zy < 4.0 && i < MAX_ITERATIONS {
    let temp = zx * zx - zy * zy + cx;
    zy = 2.0 * zx * zy + cy;
    zx = temp;
    i += 1;
  }

  i
}

#[allow(clippy::cast_possible_truncation)]
const fn get_color(i: u32) -> (u8, u8, u8) {
  if i == MAX_ITERATIONS {
    (0, 0, 0)
  } else {
    // A simple RGB gradient function
    let r = (i * 2) as u8;
    let g = (i * 5) as u8;
    let b = (i * 13) as u8;
    (r, g, b)
  }
}
