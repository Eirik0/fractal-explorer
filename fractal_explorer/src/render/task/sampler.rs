use std::cell::Cell;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::super::config::RenderConfig;
use super::super::pass::{PassMask, RenderPass};
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::palette::{Palette, Rgb};
use crate::safe_image::SafeImageView;

const NO_PIXEL: u64 = u64::MAX;
const INTERRUPT_NONE: u8 = 0;
const INTERRUPT_SPLIT: u8 = 1;
const INTERRUPT_CANCEL: u8 = 2;
const SAMPLES_FLUSH_STRIDE: u32 = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interrupt {
  Cancel,
  Split,
}

#[derive(Debug)]
pub enum StepOutcome<W> {
  Cancelled,
  Complete,
  Split { left: W, right: Option<W> },
}

#[derive(Debug)]
pub struct TaskControl {
  interrupt_flag: AtomicU8,
  samples_remaining: AtomicU64,
  can_split: bool,
  current_pixel: AtomicU64,
}

impl TaskControl {
  pub const fn new(samples_remaining: u64, can_split: bool) -> Self {
    Self {
      interrupt_flag: AtomicU8::new(INTERRUPT_NONE),
      samples_remaining: AtomicU64::new(samples_remaining),
      can_split,
      current_pixel: AtomicU64::new(NO_PIXEL),
    }
  }

  fn is_interrupted(&self) -> bool {
    self.interrupt_flag.load(Ordering::Relaxed) != INTERRUPT_NONE
  }

  fn check_interrupt(&self) -> Result<(), Interrupt> {
    let flag = self.interrupt_flag.load(Ordering::Relaxed);
    if flag == INTERRUPT_NONE {
      return Ok(());
    }
    Err(if flag == INTERRUPT_CANCEL { Interrupt::Cancel } else { Interrupt::Split })
  }

  pub fn samples_remaining(&self) -> u64 {
    self.samples_remaining.load(Ordering::Relaxed)
  }

  fn set_samples_remaining(&self, remaining: u64) {
    self.samples_remaining.store(remaining, Ordering::Relaxed);
  }

  pub fn is_splitting(&self) -> bool {
    self.interrupt_flag.load(Ordering::Relaxed) == INTERRUPT_SPLIT
  }

  pub fn can_split_above(&self, min_samples: u64) -> bool {
    self.can_split && self.interrupt_flag.load(Ordering::Relaxed) == INTERRUPT_NONE && self.samples_remaining() > min_samples
  }

  pub fn request_split(&self) {
    self.interrupt_flag.store(INTERRUPT_SPLIT, Ordering::Relaxed);
  }

  pub fn request_cancel(&self) {
    self.interrupt_flag.store(INTERRUPT_CANCEL, Ordering::Relaxed);
  }

  fn set_current_pixel(&self, pixel: Point<u32>) {
    let packed = (u64::from(pixel.x) << 32) | u64::from(pixel.y);
    self.current_pixel.store(packed, Ordering::Relaxed);
  }

  #[expect(clippy::cast_possible_truncation, reason = "low 32 bits store packed y coordinate")]
  pub fn current_pixel(&self) -> Option<Point<u32>> {
    let packed = self.current_pixel.load(Ordering::Relaxed);
    if packed == NO_PIXEL { None } else { Some(Point::new((packed >> 32) as u32, packed as u32)) }
  }
}

#[derive(Debug)]
struct SampleCounter {
  remaining: Cell<u64>,
  pixels_since_flush: Cell<u32>,
}

impl SampleCounter {
  const fn new(remaining: u64) -> Self {
    Self { remaining: Cell::new(remaining), pixels_since_flush: Cell::new(0) }
  }

  fn record(&self, control: &TaskControl, samples: u64) {
    let remaining = self.remaining.get().saturating_sub(samples);
    self.remaining.set(remaining);
    let since_flush = self.pixels_since_flush.get() + 1;
    if since_flush >= SAMPLES_FLUSH_STRIDE || samples >= u64::from(SAMPLES_FLUSH_STRIDE) {
      control.set_samples_remaining(remaining);
      self.pixels_since_flush.set(0);
    } else {
      self.pixels_since_flush.set(since_flush);
    }
  }

  fn flush(&self, control: &TaskControl) {
    control.set_samples_remaining(self.remaining.get());
    self.pixels_since_flush.set(0);
  }
}

#[derive(Debug)]
pub struct TaskContext<'a> {
  config: &'a RenderConfig,
  cartesian_space: CartesianSpace,
  control: &'a TaskControl,
  samples: SampleCounter,
}

impl<'a> TaskContext<'a> {
  pub fn new(config: &'a RenderConfig, cartesian_space: CartesianSpace, control: &'a TaskControl) -> Self {
    Self { config, cartesian_space, control, samples: SampleCounter::new(control.samples_remaining()) }
  }

  pub const fn passes(&self) -> PassMask {
    self.config.passes
  }
}

impl Drop for TaskContext<'_> {
  fn drop(&mut self) {
    self.samples.flush(self.control);
  }
}

#[derive(Clone, Copy, Debug)]
pub struct RowContext {
  render_y: f64,
  cy: f64,
  indicator_y: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct PassSampler<'a> {
  config: &'a RenderConfig,
  cartesian_space: CartesianSpace,
  control: &'a TaskControl,
  samples: &'a SampleCounter,
  image: &'a SafeImageView,
  bounds: Rect<u32>,
  pass: RenderPass,
  half_step: f64,
  samples_per_pixel: u64,
  sample_shift: u32,
  sub_step: f64,
  sub_start_offset: f64,
}

impl<'a> PassSampler<'a> {
  pub fn new(ctx: &'a TaskContext<'_>, image: &'a SafeImageView, pass: RenderPass) -> Self {
    assert!(pass.samples.is_power_of_two(), "pass samples must be a power of two");
    let sub_step = 1.0 / f64::from(pass.samples);
    Self {
      config: ctx.config,
      cartesian_space: ctx.cartesian_space,
      control: ctx.control,
      samples: &ctx.samples,
      image,
      bounds: image.bounds(),
      pass,
      half_step: f64::from(pass.step) * 0.5,
      samples_per_pixel: pass.samples_per_pixel(),
      sample_shift: pass.samples.trailing_zeros() * 2,
      sub_step,
      sub_start_offset: sub_step.mul_add(0.5, -0.5),
    }
  }

  pub fn prepare_row(&self, view_y: u32) -> RowContext {
    let render_y = f64::from(self.bounds.origin.y + view_y) + self.half_step;
    let cy = self.cartesian_space.transform_y(render_y);
    let indicator_y = self.bounds.origin.y + view_y + (self.bounds.size.height - view_y).min(self.pass.step) / 2;
    RowContext { render_y, cy, indicator_y }
  }

  pub fn sample_row_pixel(&self, view_pixel: Point<u32>, row: RowContext) -> Result<bool, Interrupt> {
    self.control.check_interrupt()?;

    let indicator_x = self.bounds.origin.x + view_pixel.x + (self.bounds.size.width - view_pixel.x).min(self.pass.step) / 2;
    self.control.set_current_pixel(Point::new(indicator_x, row.indicator_y));

    let render_x = f64::from(self.bounds.origin.x + view_pixel.x) + self.half_step;
    let (color, escaped) = if self.pass.samples == 1 {
      self.sample_single(render_x, row.cy)?
    } else {
      self.supersample(Point::new(render_x, row.render_y))?
    };

    self.pass.draw_pixel(self.image, view_pixel, color);
    self.samples.record(self.control, self.samples_per_pixel);
    Ok(escaped)
  }

  pub fn evaluate_grid_cell(&self, grid_point: Point<u32>) -> Result<bool, Interrupt> {
    let view_pixel = Point::new(grid_point.x * self.pass.step, grid_point.y * self.pass.step);
    let row = self.prepare_row(view_pixel.y);
    self.sample_row_pixel(view_pixel, row)
  }

  pub fn fill_trapped_cell(&self, grid_point: Point<u32>) {
    self.pass.draw_pixel(
      self.image,
      Point::new(grid_point.x * self.pass.step, grid_point.y * self.pass.step),
      Palette::INTERIOR_COLOR,
    );
  }

  pub fn fill_trapped_interior(&self, inner_grid_rect: Rect<u32>) {
    let step = self.pass.step;
    self.image.fill_rect(
      Rect::new(
        Point::new(inner_grid_rect.origin.x * step, inner_grid_rect.origin.y * step),
        Size::new(inner_grid_rect.size.width * step, inner_grid_rect.size.height * step),
      ),
      Palette::INTERIOR_COLOR,
    );
    self.record_skipped_cells(inner_grid_rect.size.area());
  }

  pub fn record_skipped_cells(&self, skipped_cells: u64) {
    if skipped_cells > 0 {
      self.samples.record(self.control, skipped_cells * self.samples_per_pixel);
    }
  }

  fn escape_time(&self, point: Point<f64>) -> Result<u32, Interrupt> {
    self
      .config
      .fractal
      .escape_time(point, self.config.max_iterations, || self.control.is_interrupted())
      .ok_or_else(|| self.control.check_interrupt().expect_err("interrupted escape_time must have interrupt flag set"))
  }

  fn sample_single(&self, render_x: f64, cy: f64) -> Result<(Rgb, bool), Interrupt> {
    let point = Point::new(self.cartesian_space.transform_x(render_x), cy);
    let iterations = self.escape_time(point)?;
    let color = self.config.palette.get_color(iterations, self.config.max_iterations);
    Ok((color, iterations < self.config.max_iterations))
  }

  #[expect(clippy::cast_possible_truncation, reason = "shifted channel sum is bounded to 0..=255")]
  #[expect(clippy::suboptimal_flops, reason = "exact dyadic subsample grid avoids software libm::fma in hot loop")]
  fn supersample(&self, render_point: Point<f64>) -> Result<(Rgb, bool), Interrupt> {
    let factor = self.pass.samples;
    let (start_x, start_y) = (render_point.x + self.sub_start_offset, render_point.y + self.sub_start_offset);
    let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);
    let mut any_escaped = false;

    for sub_y in 0..factor {
      let cy = self.cartesian_space.transform_y(f64::from(sub_y) * self.sub_step + start_y);
      for sub_x in 0..factor {
        self.control.check_interrupt()?;

        let cx = self.cartesian_space.transform_x(f64::from(sub_x) * self.sub_step + start_x);
        let iterations = self.escape_time(Point::new(cx, cy))?;
        any_escaped |= iterations < self.config.max_iterations;
        let color = self.config.palette.get_color(iterations, self.config.max_iterations);
        (r_sum, g_sum, b_sum) = (r_sum + u32::from(color.r), g_sum + u32::from(color.g), b_sum + u32::from(color.b));
      }
    }

    let shift = self.sample_shift;
    let half = 1_u32 << (shift - 1);
    Ok((
      Rgb::new(((r_sum + half) >> shift) as u8, ((g_sum + half) >> shift) as u8, ((b_sum + half) >> shift) as u8),
      any_escaped,
    ))
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use super::*;
  use crate::fractals::{Fractal, Julia};
  use crate::palette::ColorStep;
  use crate::safe_image::SafeImage;

  #[test]
  fn test_task_control_current_pixel_and_interrupt_transitions() {
    let control = TaskControl::new(100, true);
    assert_eq!(control.current_pixel(), None);
    assert!(!control.is_interrupted());
    assert_eq!(control.check_interrupt(), Ok(()));
    assert!(control.can_split_above(50));

    control.set_current_pixel(Point::new(0, 0));
    assert_eq!(control.current_pixel(), Some(Point::new(0, 0)));

    control.set_current_pixel(Point::new(3_840, 2_160));
    assert_eq!(control.current_pixel(), Some(Point::new(3_840, 2_160)));

    control.request_split();
    assert!(control.is_interrupted());
    assert!(control.is_splitting());
    assert!(!control.can_split_above(50));
    assert_eq!(control.check_interrupt(), Err(Interrupt::Split));

    control.request_cancel();
    assert!(control.is_interrupted());
    assert_eq!(control.check_interrupt(), Err(Interrupt::Cancel));
  }

  #[test]
  fn test_pass_sampler_escape_time_propagates_split_and_cancel_interrupts() {
    let size = Size::new(1, 1);
    let image = Arc::new(SafeImage::new(size));
    let view = image.as_view();
    let cartesian_space = CartesianSpace::new(size, Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
    let mut config = RenderConfig::new(1);
    config.max_iterations = 5_000;
    let cusp = Point::new(0.25 + 1.0e-10, 0.0);

    let split_control = TaskControl::new(1, true);
    split_control.request_split();
    let split_ctx = TaskContext::new(&config, cartesian_space, &split_control);
    let split_sampler = PassSampler::new(&split_ctx, &view, RenderPass { step: 1, samples: 1 });
    assert_eq!(split_sampler.escape_time(cusp), Err(Interrupt::Split));

    let cancel_control = TaskControl::new(1, true);
    cancel_control.request_cancel();
    let cancel_ctx = TaskContext::new(&config, cartesian_space, &cancel_control);
    let cancel_sampler = PassSampler::new(&cancel_ctx, &view, RenderPass { step: 1, samples: 1 });
    assert_eq!(cancel_sampler.escape_time(cusp), Err(Interrupt::Cancel));
  }

  #[test]
  fn test_supersample_rounds_power_of_two_channel_averages() {
    let size = Size::new(1, 1);
    let image = Arc::new(SafeImage::new(size));
    let view = image.as_view();
    // Pixel (0, 0) spans [1.5, 2.5] x [-0.5, 0.5]: left 2 sub-samples are inside |z| < 2 (black), right 2 escape (white).
    let cartesian_space = CartesianSpace::new(size, Rect::new(Point::new(1.5, -0.5), Size::new(1.0, 1.0)));
    let mut config = RenderConfig::new(1);
    config.fractal = Fractal::Julia { julia: Julia { c: Point::new(0.0, 0.0) } };
    config.max_iterations = 1;
    config.palette = Arc::new(Palette::new(&[ColorStep { color: Rgb::WHITE, steps: 1 }]));

    let control = TaskControl::new(4, false);
    {
      let ctx = TaskContext::new(&config, cartesian_space, &control);
      let sampler = PassSampler::new(&ctx, &view, RenderPass { step: 1, samples: 2 });
      let row = sampler.prepare_row(0);
      assert_eq!(sampler.sample_row_pixel(Point::new(0, 0), row), Ok(true));
    }
    assert_eq!(control.samples_remaining(), 0);

    // (2 * 255 + 2) >> 2 == 128 rather than truncating 510 >> 2 == 127.
    assert_eq!(image.pixels().collect::<Vec<_>>(), vec![Rgb::new(128, 128, 128).to_u32()]);
  }

  #[test]
  fn test_sample_counter_batches_relaxed_stores_flushes_large_batches_and_flushes_on_context_drop() {
    let control = TaskControl::new(200, true);
    let counter = SampleCounter::new(200);
    for _ in 0..(SAMPLES_FLUSH_STRIDE - 1) {
      counter.record(&control, 1);
    }
    assert_eq!(control.samples_remaining(), 200);

    counter.record(&control, 1);
    let after_stride = 200 - u64::from(SAMPLES_FLUSH_STRIDE);
    assert_eq!(control.samples_remaining(), after_stride);

    counter.record(&control, u64::from(SAMPLES_FLUSH_STRIDE));
    assert_eq!(control.samples_remaining(), after_stride - u64::from(SAMPLES_FLUSH_STRIDE));

    let config = RenderConfig::new(1);
    let size = Size::new(1, 1);
    let image = Arc::new(SafeImage::new(size));
    let view = image.as_view();
    let cartesian_space = CartesianSpace::new(size, Rect::new(Point::new(-2.0, -2.0), Size::new(4.0, 4.0)));
    let drop_control = TaskControl::new(10, false);
    {
      let ctx = TaskContext::new(&config, cartesian_space, &drop_control);
      let sampler = PassSampler::new(&ctx, &view, RenderPass { step: 1, samples: 1 });
      let row = sampler.prepare_row(0);
      assert!(sampler.sample_row_pixel(Point::new(0, 0), row).is_ok());
      assert_eq!(drop_control.samples_remaining(), 10);
    }
    assert_eq!(drop_control.samples_remaining(), 9);
  }
}
