use std::num::NonZeroU32;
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
  max_threads: NonZeroU32,
  thread_count: NonZeroU32,
}

impl RenderConfig {
  #[must_use]
  pub fn new(max_threads: NonZeroU32) -> Self {
    let default_threads = (max_threads.get() * 3 / 4).max(1);
    let thread_count = NonZeroU32::new(default_threads).expect("clamped default threads >= 1");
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

  #[must_use]
  pub const fn max_threads(&self) -> NonZeroU32 {
    self.max_threads
  }

  #[must_use]
  pub const fn thread_count(&self) -> NonZeroU32 {
    self.thread_count
  }

  pub fn set_thread_count(&mut self, thread_count: NonZeroU32) {
    self.thread_count = thread_count.min(self.max_threads);
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<RenderStrategy>();
  assert_send_sync::<RenderConfig>();
};

#[cfg(test)]
mod tests {
  use super::*;

  fn nz(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("non-zero thread count")
  }

  #[test]
  fn test_render_config_defaults_from_nonzero_max_threads() {
    let single_config = RenderConfig::new(nz(1));
    assert_eq!(single_config.max_threads(), nz(1));
    assert_eq!(single_config.thread_count(), nz(1));

    let eight_config = RenderConfig::new(nz(8));
    assert_eq!(eight_config.max_threads(), nz(8));
    assert_eq!(eight_config.thread_count(), nz(6));
    assert_eq!(eight_config.max_iterations, DEFAULT_MAX_ITERATIONS);
    assert_eq!(eight_config.strategy, RenderStrategy::FloodFillBreadthFirst);
    assert_eq!(eight_config.passes, PassMask::DEFAULT);
    assert_eq!(eight_config.fractal, Fractal::Mandelbrot);
    assert_eq!(eight_config.palette.steps(), Palette::default().steps());
  }

  #[test]
  fn test_render_config_set_thread_count_clamps_to_max_threads() {
    let mut config = RenderConfig::new(nz(8));
    config.set_thread_count(nz(4));
    assert_eq!(config.thread_count(), nz(4));

    config.set_thread_count(nz(64));
    assert_eq!(config.thread_count(), nz(8));
  }
}
