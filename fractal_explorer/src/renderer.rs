use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

// Image dimensions
const WIDTH: usize = 800;
const HEIGHT: usize = 600;

// Shared state to hold the current image buffer.
// We use RGBA, so 4 bytes per pixel.
pub type ImageBuffer = Arc<Vec<AtomicU8>>;

pub struct Renderer {
  pub buffer: ImageBuffer,
}

impl Renderer {
  pub fn new() -> Self {
    let buffer = Arc::new((0..WIDTH * HEIGHT * 4).map(|_| AtomicU8::new(0)).collect());
    Self { buffer }
  }

  pub fn render(&self) {
    let buffer = self.buffer.clone();
    std::thread::spawn(move || {
      render_fractal_internal(buffer);
    });
  }
}

// The internal rendering logic for the Mandelbrot fractal.
fn render_fractal_internal(buffer: ImageBuffer) {
  let max_iterations = 100;

  // Infinite loop to restart rendering once finished (for demo purposes)
  loop {
    // Reset buffer to black
    for pixel in buffer.iter() {
      pixel.store(0, Ordering::Relaxed);
    }

    // Render Row by Row
    for y in 0..HEIGHT {
      for x in 0..WIDTH {
        // Map pixel coordinate to complex plane
        let cx = (x as f64 / WIDTH as f64) * 3.5 - 2.5;
        let cy = (y as f64 / HEIGHT as f64) * 2.0 - 1.0;

        let mut zx = 0.0;
        let mut zy = 0.0;
        let mut i = 0;

        while zx * zx + zy * zy < 4.0 && i < max_iterations {
          let temp = zx * zx - zy * zy + cx;
          zy = 2.0 * zx * zy + cy;
          zx = temp;
          i += 1;
        }

        // Simple coloring logic
        let (r, g, b) = if i == max_iterations {
          (0, 0, 0)
        } else {
          // A simple RGB gradient function
          let r = (i * 2) as u8;
          let g = (i * 5) as u8;
          let b = (i * 13) as u8;
          (r, g, b)
        };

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
    std::thread::sleep(Duration::from_secs(2));
  }
}
