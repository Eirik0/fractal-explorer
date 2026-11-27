use std::sync::Arc;

use crate::fractals::Fractal;
use crate::palette::Palette;

const DEFAULT_MAX_ITERATIONS: u32 = 100_000;
const DEFAULT_RENDER_INDICATOR: bool = true;

#[derive(Clone, Debug)]
pub struct RenderConfig {
  pub fractal: Fractal,
  pub max_iterations: u32,
  pub render_indicator: bool,
  pub palette: Arc<Palette>,
  max_threads: usize,
  thread_count: usize,
}

impl RenderConfig {
  pub fn new(max_threads: usize) -> Self {
    let max_threads = max_threads.max(1);
    let thread_count = (max_threads * 3 / 4).max(1);
    Self {
      fractal: Fractal::Mandelbrot,
      max_iterations: DEFAULT_MAX_ITERATIONS,
      render_indicator: DEFAULT_RENDER_INDICATOR,
      palette: Arc::new(Palette::default()),
      max_threads,
      thread_count,
    }
  }

  pub const fn max_threads(&self) -> usize {
    self.max_threads
  }

  pub const fn thread_count(&self) -> usize {
    self.thread_count
  }

  pub fn set_thread_count(&mut self, thread_count: usize) {
    self.thread_count = thread_count.clamp(1, self.max_threads);
  }
}
