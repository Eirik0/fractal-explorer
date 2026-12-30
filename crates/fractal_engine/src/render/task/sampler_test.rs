use std::num::NonZeroU32;
use std::sync::Arc;

use fractal_core::{CartesianSpace, ColorStep, SafeImage, TaskControl, ViewTransform};
use proptest::prelude::*;

use super::*;
use crate::fractals::{Fractal, Julia, KernelDispatch};
use crate::render::config::RenderConfig;
use crate::render::task::context::{TaskMode, YieldBudget};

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

  let split_control = TaskControl::new(1, 5, true);
  split_control.request_split();
  let split_context =
    TaskContext::new(&config, cartesian_space, &split_control, TaskMode::Unbounded);
  let split_sampler =
    PassSampler::new(&split_context, &view, 5, RenderPass { step: 1, samples: 1 });
  assert_eq!(split_sampler.escape_time(cusp), Err(Interrupt::Split));

  let cancel_control = TaskControl::new(1, 5, true);
  cancel_control.request_cancel();
  let cancel_context =
    TaskContext::new(&config, cartesian_space, &cancel_control, TaskMode::Unbounded);
  let cancel_sampler =
    PassSampler::new(&cancel_context, &view, 5, RenderPass { step: 1, samples: 1 });
  assert_eq!(cancel_sampler.escape_time(cusp), Err(Interrupt::Cancel));

  let yield_control = TaskControl::new(2, 5, true);
  let expired_clock = || 10_000_u64;
  let yield_context = TaskContext::new(
    &config,
    cartesian_space,
    &yield_control,
    TaskMode::Cooperative { budget: YieldBudget::new(10_000, &expired_clock) },
  );
  let yield_sampler =
    PassSampler::new(&yield_context, &view, 5, RenderPass { step: 1, samples: 1 });
  // Before any progress is recorded, an expired budget must not stall pixel 0.
  assert_eq!(yield_sampler.escape_time(cusp), Ok(5_000));
  // Once progress has been made in the slice, an expired budget triggers a cooperative yield.
  assert!(!yield_context.record_samples(1, 1));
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

  let control = TaskControl::new(4, 6, false);
  {
    let context = TaskContext::new(&config, cartesian_space, &control, TaskMode::Unbounded);
    let sampler = PassSampler::new(&context, &view, 6, RenderPass { step: 1, samples: 2 });
    let row = sampler.prepare_row(0);
    assert_eq!(sampler.sample_row_pixel(Point::new(0, 0), row), Ok(true));
  }
  assert_eq!(control.samples_remaining(), 0);

  // (2 * 255 + 2) >> 2 == 128 rather than truncating 510 >> 2 == 127.
  assert_eq!(image.pixels().collect::<Vec<_>>(), vec![Rgb::new(128, 128, 128).to_u32()]);

  // Asymmetric vertical split (`y` in [1.5, 2.5]): top 2 sub-samples escape (y = 2.25 -> |z| > 2),
  // bottom 2 stay trapped (y = 1.75 -> |z| < 2), verifying `cy1 = transform_y(sub_step + start.y)`.
  let vertical_image = Arc::new(SafeImage::new(size));
  let vertical_view = vertical_image.as_view();
  let vertical_space =
    CartesianSpace::new(size, Rect::new(Point::new(-0.5, 1.5), Size::new(1.0, 1.0)));
  let vertical_control = TaskControl::new(4, 6, false);
  {
    let context = TaskContext::new(&config, vertical_space, &vertical_control, TaskMode::Unbounded);
    let sampler = PassSampler::new(&context, &vertical_view, 6, RenderPass { step: 1, samples: 2 });
    let row = sampler.prepare_row(0);
    assert_eq!(sampler.sample_row_pixel(Point::new(0, 0), row), Ok(true));
  }
  assert_eq!(vertical_image.pixels().collect::<Vec<_>>(), vec![Rgb::new(128, 128, 128).to_u32()]);
}

#[test]
fn supersample_8x8_matches_unbatched_reference_grid() {
  let size = Size::new(4, 4);
  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
  let space = CartesianSpace::new(size, bounds);
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 32;

  let pass = RenderPass { step: 1, samples: 8 };
  let control = TaskControl::new(16 * 64, 8, false);
  {
    let context = TaskContext::new(&config, space, &control, TaskMode::Unbounded);
    let sampler = PassSampler::new(&context, &view, 8, pass);
    for py in 0..size.height {
      let row = sampler.prepare_row(py);
      for px in 0..size.width {
        sampler.sample_row_pixel(Point::new(px, py), row).unwrap();
      }
    }
  }
  assert_eq!(control.samples_remaining(), 0);

  let mut expected = Vec::with_capacity(16);
  for py in 0..size.height {
    for px in 0..size.width {
      let mut sum_r = 0_u32;
      let mut sum_g = 0_u32;
      let mut sum_b = 0_u32;
      for sub_y in 0..8_u32 {
        let cy = space.transform_y(f64::from(py) + (f64::from(sub_y) + 0.5) / 8.0);
        for sub_x in 0..8_u32 {
          let cx = space.transform_x(f64::from(px) + (f64::from(sub_x) + 0.5) / 8.0);
          let iters = config
            .fractal
            .escape_time(Point::new(cx, cy), config.max_iterations, || false)
            .unwrap();
          let color = config.palette.color(iters, config.max_iterations);
          sum_r += u32::from(color.r);
          sum_g += u32::from(color.g);
          sum_b += u32::from(color.b);
        }
      }
      let rgb = Rgb::new(
        u8::try_from((sum_r + 32) >> 6).unwrap(),
        u8::try_from((sum_g + 32) >> 6).unwrap(),
        u8::try_from((sum_b + 32) >> 6).unwrap(),
      );
      expected.push(rgb.to_u32());
    }
  }
  assert_eq!(image.pixels().collect::<Vec<_>>(), expected);
}

#[test]
fn pass_sampler_centers_progress_indicators_and_ignores_zero_skipped_cells() {
  // Split a 32x32 image horizontally then vertically to get a non-zero-origin sub-view at (16, 16)
  // with size 16x16.
  let image = Arc::new(SafeImage::new(Size::new(32, 32)));
  let (_, right_half) = image.as_view().split_longest_axis(1);
  let (_, bottom_right) = right_half.split_longest_axis(1);
  assert_eq!(bottom_right.bounds(), Rect::new(Point::new(16, 16), Size::new(16, 16)));

  let space =
    CartesianSpace::new(Size::new(32, 32), Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 8;

  let control = TaskControl::new(256, 3, false);
  let context = TaskContext::new(&config, space, &control, TaskMode::Unbounded);
  let sampler = PassSampler::new(&context, &bottom_right, 3, RenderPass { step: 4, samples: 1 });

  let interior_row = sampler.prepare_row(4);
  assert_eq!(interior_row.render_y, 22.0);
  assert_eq!(interior_row.indicator_y, 22);
  let clipped_row = sampler.prepare_row(14);
  assert_eq!(clipped_row.render_y, 32.0);
  assert_eq!(clipped_row.indicator_y, 31);

  sampler.sample_row_pixel(Point::new(4, 4), interior_row).unwrap();
  assert_eq!(control.current_pixel(), Some(Point::new(22, 22)));
  sampler.sample_row_pixel(Point::new(14, 14), clipped_row).unwrap();
  assert_eq!(control.current_pixel(), Some(Point::new(31, 31)));

  sampler.sample_row_4(Point::new(0, 4), interior_row).unwrap();
  assert_eq!(control.current_pixel(), Some(Point::new(18, 22)));

  let step_two_sampler =
    PassSampler::new(&context, &bottom_right, 4, RenderPass { step: 2, samples: 1 });
  let step_two_row = step_two_sampler.prepare_row(4);
  step_two_sampler.sample_row_4(Point::new(4, 4), step_two_row).unwrap();
  assert_eq!(control.current_pixel(), Some(Point::new(21, 21)));

  // Zero skipped cells must not count as samples or prematurely flush dirty tiles.
  let flush_image = Arc::new(SafeImage::new(Size::new(8, 8)));
  let flush_view = flush_image.as_view();
  let flush_control = TaskControl::new(100, 5, false);
  let flush_context = TaskContext::new(&config, space, &flush_control, TaskMode::Unbounded);
  let flush_sampler =
    PassSampler::new(&flush_context, &flush_view, 5, RenderPass { step: 1, samples: 1 });
  flush_sampler.fill_trapped_cell(Point::new(0, 0));
  for _ in 0..128 {
    flush_sampler.record_skipped_cells(0);
  }
  let mut drained = Vec::new();
  flush_image.drain_dirty_tiles(|tile| drained.push(tile));
  assert!(drained.is_empty(), "zero skipped cells must not flush dirty batch: {drained:?}");
}

#[test]
fn rotated_sampler_preserves_zero_ulp_tile_split_and_scalar_oracle_parity() {
  let size = Size::new(12, 8);
  let mut space = CartesianSpace::new(size, Rect::new(Point::new(-1.6, -1.2), Size::new(2.8, 2.4)));
  space.transform_view(ViewTransform {
    anchor: Point::new(6.0, 4.0),
    delta_rotation: 0.73,
    ..ViewTransform::default()
  });
  assert!(space.is_rotated());

  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 48;

  for (pass, test_size) in [
    (RenderPass { step: 1, samples: 1 }, size),
    (RenderPass { step: 1, samples: 2 }, size),
    (RenderPass { step: 1, samples: 4 }, size),
    (RenderPass { step: 1, samples: 8 }, Size::new(4, 4)),
  ] {
    let mut pass_space = space;
    pass_space.set_image_size(test_size);
    let whole_pixels = render_whole_pass(&config, pass_space, test_size, pass);
    let split_pixels = render_quad_split_pass(&config, pass_space, test_size, pass);
    assert_eq!(whole_pixels, split_pixels, "rotated tile-split mismatch on pass {pass:?}");
    let oracle_pixels = render_scalar_oracle(&config, pass_space, test_size, pass.samples);
    assert_eq!(whole_pixels, oracle_pixels, "rotated scalar oracle mismatch on pass {pass:?}");
  }
}

#[test]
fn rotated_supersample_polls_cooperative_yield_budget_at_8x8() {
  let size = Size::new(1, 1);
  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  let mut space = CartesianSpace::new(size, Rect::new(Point::new(-1.6, -1.2), Size::new(2.8, 2.4)));
  space.transform_view(ViewTransform {
    anchor: Point::new(0.5, 0.5),
    delta_rotation: 0.73,
    ..ViewTransform::default()
  });
  let mut config = RenderConfig::new(NonZeroU32::MIN);
  config.max_iterations = 4;

  let control = TaskControl::new(64, 8, true);
  let expired_clock = || 10_000_u64;
  let context = TaskContext::new(
    &config,
    space,
    &control,
    TaskMode::Cooperative { budget: YieldBudget::new(10_000, &expired_clock) },
  );
  assert!(!context.record_samples(1, 1));
  let sampler = PassSampler::new(&context, &view, 8, RenderPass { step: 1, samples: 8 });
  let row = sampler.prepare_row(0);
  assert_eq!(sampler.sample_row_pixel(Point::new(0, 0), row), Err(Interrupt::Yield));
}

fn render_whole_pass(
  config: &RenderConfig,
  space: CartesianSpace,
  size: Size<u32>,
  pass: RenderPass,
) -> Vec<u32> {
  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  let control = TaskControl::new(100_000, 5, false);
  let context = TaskContext::new(config, space, &control, TaskMode::Unbounded);
  let sampler = PassSampler::new(&context, &view, 5, pass);
  for py in 0..size.height {
    let row = sampler.prepare_row(py);
    if pass.samples == 1 {
      for px in (0..size.width).step_by(4) {
        sampler.sample_row_4(Point::new(px, py), row).unwrap();
      }
    } else {
      for px in 0..size.width {
        sampler.sample_row_pixel(Point::new(px, py), row).unwrap();
      }
    }
  }
  image.pixels().collect()
}

fn render_quad_split_pass(
  config: &RenderConfig,
  space: CartesianSpace,
  size: Size<u32>,
  pass: RenderPass,
) -> Vec<u32> {
  let image = Arc::new(SafeImage::new(size));
  let (left, right) = image.as_view().split_vertically(1);
  let (top_left, bottom_left) = left.split_horizontally(1);
  let (top_right, bottom_right) = right.split_horizontally(1);
  for sub_view in [top_left, bottom_left, top_right, bottom_right] {
    let sub_bounds = sub_view.bounds();
    let control = TaskControl::new(100_000, 5, false);
    let context = TaskContext::new(config, space, &control, TaskMode::Unbounded);
    let sampler = PassSampler::new(&context, &sub_view, 5, pass);
    for vy in 0..sub_bounds.size.height {
      let row = sampler.prepare_row(vy);
      for vx in 0..sub_bounds.size.width {
        sampler.sample_row_pixel(Point::new(vx, vy), row).unwrap();
      }
    }
  }
  image.pixels().collect()
}

fn render_scalar_oracle(
  config: &RenderConfig,
  space: CartesianSpace,
  size: Size<u32>,
  samples: u32,
) -> Vec<u32> {
  let dispatch = KernelDispatch::detect();
  let shift = samples.trailing_zeros() * 2;
  let half = if shift == 0 { 0 } else { 1_u32 << (shift - 1) };
  let mut expected = Vec::with_capacity((size.width * size.height) as usize);
  for py in 0..size.height {
    for px in 0..size.width {
      let mut sum_r = 0_u32;
      let mut sum_g = 0_u32;
      let mut sum_b = 0_u32;
      for sub_y in 0..samples {
        let sy = f64::from(py) + (f64::from(sub_y) + 0.5) / f64::from(samples);
        for sub_x in 0..samples {
          let sx = f64::from(px) + (f64::from(sub_x) + 0.5) / f64::from(samples);
          let point = space.rotated_row(sy).transform_x(sx);
          let iters =
            dispatch.eval_1(config.fractal, point, config.max_iterations, || false).unwrap();
          let color = config.palette.color(iters, config.max_iterations);
          sum_r += u32::from(color.r);
          sum_g += u32::from(color.g);
          sum_b += u32::from(color.b);
        }
      }
      let rgb = Rgb::new(
        u8::try_from((sum_r + half) >> shift).unwrap(),
        u8::try_from((sum_g + half) >> shift).unwrap(),
        u8::try_from((sum_b + half) >> shift).unwrap(),
      );
      expected.push(rgb.to_u32());
    }
  }
  expected
}

#[test]
fn pass_sampler_triggers_wake_latch_on_pass_change_and_drop() {
  use std::sync::atomic::{AtomicUsize, Ordering};

  use super::super::super::wake::FrameWakeLatch;

  let wakes = Arc::new(AtomicUsize::new(0));
  let latch = FrameWakeLatch::new({
    let wakes = Arc::clone(&wakes);
    move || {
      wakes.fetch_add(1, Ordering::Relaxed);
    }
  });
  let size = Size::new(4, 4);
  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  let space = CartesianSpace::new(size, Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
  let config = RenderConfig::new(NonZeroU32::MIN);
  let control = TaskControl::new(16, 4, false);
  let context = TaskContext::new(&config, space, &control, TaskMode::WakeLatch { latch: &latch });

  latch.arm();
  let sampler = PassSampler::new(&context, &view, 5, RenderPass { step: 1, samples: 1 });
  assert_eq!(wakes.load(Ordering::Relaxed), 1);

  latch.arm();
  let row = sampler.prepare_row(0);
  sampler.sample_row_pixel(Point::new(0, 0), row).unwrap();
  drop(sampler);
  assert_eq!(wakes.load(Ordering::Relaxed), 2);
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_dyadic_subsample_offsets_and_shift_rounding_are_exact(
    k in 1_u32..=6,
    channel_values in proptest::collection::vec(any::<u8>(), 1..=64),
  ) {
    let samples = 1_u32 << k;
    let total = 1_u32 << (2 * k);
    let size = Size::new(1, 1);
    let image = Arc::new(SafeImage::new(size));
    let view = image.as_view();
    let space = CartesianSpace::new(size, Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
    let config = RenderConfig::new(NonZeroU32::MIN);
    let control = TaskControl::new(u64::from(total), 6, false);
    let context = TaskContext::new(&config, space, &control, TaskMode::Unbounded);
    let sampler = PassSampler::new(&context, &view, 6, RenderPass { step: 1, samples });

    prop_assert_eq!(sampler.sample_shift, 2 * k);
    prop_assert_eq!((sampler.sub_step * f64::from(samples)).to_bits(), 1.0_f64.to_bits());
    let first_center = sampler.sub_start_offset;
    let last_center = sampler.sub_start_offset + f64::from(samples - 1) * sampler.sub_step;
    // Symmetric dyadic grid around 0.0 introduces 0-ULP representation error.
    prop_assert_eq!((first_center + last_center).to_bits(), 0.0_f64.to_bits());

    // Repeat the generated channel pattern to fill all S^2 sub-samples and verify shift rounding
    // matches exact integer round-half-up arithmetic.
    let mut sum = 0_u32;
    for i in 0..usize::try_from(total).unwrap() {
      sum += u32::from(channel_values[i % channel_values.len()]);
    }
    let half = 1_u32 << (sampler.sample_shift - 1);
    let shifted = (sum + half) >> sampler.sample_shift;
    let exact_round_half_up = (2 * sum + total) / (2 * total);
    prop_assert_eq!(shifted, exact_round_half_up);
    prop_assert!(shifted <= 255);
  }
}
