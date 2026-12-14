use super::*;

fn nz(value: u32) -> NonZeroU32 {
  NonZeroU32::new(value).unwrap()
}

#[test]
fn render_config_defaults_from_nonzero_max_threads() {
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
fn render_config_set_thread_count_clamps_to_max_threads() {
  let mut config = RenderConfig::new(nz(8));
  config.set_thread_count(nz(4));
  assert_eq!(config.thread_count(), nz(4));

  config.set_thread_count(nz(64));
  assert_eq!(config.thread_count(), nz(8));
}
