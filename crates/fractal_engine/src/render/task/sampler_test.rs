use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{CartesianSpace, ColorStep, SafeImage, TaskControl};

use super::*;
use crate::fractals::{Fractal, Julia};
use crate::render::config::RenderConfig;
use crate::render::task::context::YieldBudget;

#[test]
fn pass_sampler_escape_time_propagates_split_cancel_and_yield_interrupts() {
  let size = Size::new(1, 1);
  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  let cartesian_space =
    CartesianSpace::new(size, Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 5_000;
  let cusp = Point::new(0.25 + 1.0e-10, 0.0);

  let split_control = TaskControl::new(1, true);
  split_control.request_split();
  let split_ctx = TaskContext::new(&config, cartesian_space, &split_control, None);
  let split_sampler = PassSampler::new(&split_ctx, &view, RenderPass { step: 1, samples: 1 });
  assert_eq!(split_sampler.escape_time(cusp), Err(Interrupt::Split));

  let cancel_control = TaskControl::new(1, true);
  cancel_control.request_cancel();
  let cancel_ctx = TaskContext::new(&config, cartesian_space, &cancel_control, None);
  let cancel_sampler = PassSampler::new(&cancel_ctx, &view, RenderPass { step: 1, samples: 1 });
  assert_eq!(cancel_sampler.escape_time(cusp), Err(Interrupt::Cancel));

  let yield_control = TaskControl::new(2, true);
  let expired_clock = || 10_000_u64;
  let yield_ctx = TaskContext::new(
    &config,
    cartesian_space,
    &yield_control,
    Some(YieldBudget::new(10_000, &expired_clock)),
  );
  let yield_sampler = PassSampler::new(&yield_ctx, &view, RenderPass { step: 1, samples: 1 });
  // Before any progress is recorded, an expired budget must not stall pixel 0.
  assert_eq!(yield_sampler.escape_time(cusp), Ok(5_000));
  // Once progress has been made in the slice, an expired budget triggers a cooperative yield.
  assert!(!yield_ctx.record_samples(1, 1));
  assert_eq!(yield_sampler.escape_time(cusp), Err(Interrupt::Yield));
}

#[test]
fn supersample_rounds_power_of_two_channel_averages() {
  let size = Size::new(1, 1);
  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  // Pixel (0, 0) spans [1.5, 2.5] x [-0.5, 0.5]: left 2 sub-samples are inside |z| < 2 (black),
  // right 2 escape (white).
  let cartesian_space =
    CartesianSpace::new(size, Rect::new(Point::new(1.5, -0.5), Size::new(1.0, 1.0)));
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.fractal = Fractal::Julia { julia: Julia { c: Point::new(0.0, 0.0) } };
  config.max_iterations = 1;
  config.palette = Arc::new(Palette::new(&[ColorStep { color: Rgb::WHITE, steps: 1 }]));

  let control = TaskControl::new(4, false);
  {
    let ctx = TaskContext::new(&config, cartesian_space, &control, None);
    let sampler = PassSampler::new(&ctx, &view, RenderPass { step: 1, samples: 2 });
    let row = sampler.prepare_row(0);
    assert_eq!(sampler.sample_row_pixel(Point::new(0, 0), row), Ok(true));
  }
  assert_eq!(control.samples_remaining(), 0);

  // (2 * 255 + 2) >> 2 == 128 rather than truncating 510 >> 2 == 127.
  assert_eq!(image.pixels().collect::<Vec<_>>(), vec![Rgb::new(128, 128, 128).to_u32()]);
}
