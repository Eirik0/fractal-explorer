use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

// Image dimensions
const WIDTH: usize = 800;
const HEIGHT: usize = 600;
const MAX_ITERATIONS: u32 = 100;

// Shared state to hold the current image buffer.
// We use RGBA, so 4 bytes per pixel.
pub type ImageBuffer = Arc<Vec<AtomicU8>>;

#[derive(Clone)]
pub struct Renderer {
  pub buffer: ImageBuffer,
  pub is_interrupted: Arc<AtomicBool>,
}

impl Renderer {
  pub fn new() -> Self {
    Self {
      buffer: Arc::new((0..WIDTH * HEIGHT * 4).map(|_| AtomicU8::new(0)).collect()),
      is_interrupted: Arc::new(AtomicBool::new(false)),
    }
  }

  pub fn render(&self) {
    self.is_interrupted.store(false, Ordering::SeqCst);
    let buffer = self.buffer.clone();
    let is_interrupted = self.is_interrupted.clone();
    std::thread::spawn(move || {
      render_fractal(&buffer, &is_interrupted);
    });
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

    // Render Row by Row
    for y in 0..HEIGHT {
      if is_interrupted.load(Ordering::Relaxed) {
        break;
      }
      for x in 0..WIDTH {
        // Map pixel coordinate to complex plane
        let cx = (x as f64 / WIDTH as f64) * 3.5 - 2.5;
        let cy = (y as f64 / HEIGHT as f64) * 2.0 - 1.0;

        let i = count_mandelbrot_iterations(cx, cy);
        let (r, g, b) = get_color(i);

        // Update the shared buffer
        // 4 bytes per pixel: R, G, B, Alpha
        let idx = (y * WIDTH + x) * 4;
        buffer[idx].store(r, Ordering::Relaxed);
        buffer[idx + 1].store(g, Ordering::Relaxed);
        buffer[idx + 2].store(b, Ordering::Relaxed);
        buffer[idx + 3].store(255, Ordering::Relaxed); // Alpha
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
