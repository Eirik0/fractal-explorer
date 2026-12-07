use std::sync::Arc;

use fractal_core::Palette;

use super::pass::PassMask;
use crate::fractals::Fractal;

pub const MAX_ITERATIONS: u32 = 1_000_000;
const DEFAULT_MAX_ITERATIONS: u32 = 100_000;

const _: () = assert!(DEFAULT_MAX_ITERATIONS >= 1 && DEFAULT_MAX_ITERATIONS <= MAX_ITERATIONS);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RenderStrategy {
  #[default]
  FloodFillBreadthFirst,
  FloodFillDepthFirst,
  MarianiSilver,
  Scanline,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderConfig {
  pub fractal: Fractal,
  pub max_iterations: u32,
  pub strategy: RenderStrategy,
  pub passes: PassMask,
  pub palette: Arc<Palette>,
  max_threads: usize,
  thread_count: usize,
}

impl RenderConfig {
  #[must_use]
  pub fn new(max_threads: usize) -> Self {
    let max_threads = max_threads.max(1);
    let thread_count = (max_threads * 3 / 4).max(1);
    Self {
      fractal: Fractal::Mandelbrot,
      max_iterations: DEFAULT_MAX_ITERATIONS,
      strategy: RenderStrategy::default(),
      passes: PassMask::DEFAULT,
      palette: Arc::new(Palette::default()),
      max_threads,
      thread_count,
    }
  }

  #[inline]
  #[must_use]
  pub const fn max_threads(&self) -> usize {
    self.max_threads
  }

  #[inline]
  #[must_use]
  pub const fn thread_count(&self) -> usize {
    self.thread_count
  }

  pub fn set_thread_count(&mut self, thread_count: usize) {
    assert!(thread_count >= 1, "thread count must be at least 1");
    self.thread_count = thread_count.min(self.max_threads);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_render_config_defaults_and_zero_max_threads_clamp() {
    let zero_config = RenderConfig::new(0);
    assert_eq!(zero_config.max_threads(), 1);
    assert_eq!(zero_config.thread_count(), 1);

    let single_config = RenderConfig::new(1);
    assert_eq!(single_config.max_threads(), 1);
    assert_eq!(single_config.thread_count(), 1);

    let eight_config = RenderConfig::new(8);
    assert_eq!(eight_config.max_threads(), 8);
    assert_eq!(eight_config.thread_count(), 6);
    assert_eq!(eight_config.max_iterations, DEFAULT_MAX_ITERATIONS);
    assert_eq!(eight_config.strategy, RenderStrategy::FloodFillBreadthFirst);
    assert_eq!(eight_config.passes, PassMask::DEFAULT);
    assert_eq!(eight_config.fractal, Fractal::Mandelbrot);
    assert_eq!(eight_config.palette.steps(), Palette::default().steps());
  }

  #[test]
  fn test_render_config_set_thread_count_clamps_to_max_threads() {
    let mut config = RenderConfig::new(8);
    config.set_thread_count(4);
    assert_eq!(config.thread_count(), 4);

    config.set_thread_count(64);
    assert_eq!(config.thread_count(), 8);
  }
}
