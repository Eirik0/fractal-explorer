use fractal_core::{DirtyTileBatch, Interrupt, Palette, Point, Rect, Rgb, SafeImageView, Size};

use super::super::pass::RenderPass;
use super::context::TaskContext;

#[derive(Clone, Copy, Debug)]
pub(super) struct RowContext {
  render_y: f64,
  cy: f64,
  indicator_y: u32,
}

#[derive(Debug)]
pub(super) struct PassSampler<'a> {
  context: &'a TaskContext<'a>,
  image: &'a SafeImageView,
  dirty_batch: DirtyTileBatch<'a>,
  bounds: Rect<u32>,
  pass: RenderPass,
  half_step: f64,
  samples_per_pixel: u64,
  sample_shift: u32,
  sub_step: f64,
  sub_start_offset: f64,
}

impl<'a> PassSampler<'a> {
  // Computes exact dyadic subsample steps and power-of-two shift rounding once per pass and
  // publishes `pass_index` (`Ordering::Release`) right after any prior pass's `DirtyTileBatch`
  // dropped.
  // proof-ref: math_01#dyadic-subsample-exactness-and-shift-rounding
  pub(super) fn new(
    context: &'a TaskContext<'a>,
    image: &'a SafeImageView,
    pass_index: usize,
    pass: RenderPass,
  ) -> Self {
    assert!(pass.samples.is_power_of_two(), "pass samples must be a power of two");
    context.control().set_current_pass(u8::try_from(pass_index).expect("pass index fits in u8"));
    let sub_step = 1.0 / f64::from(pass.samples);
    Self {
      context,
      image,
      dirty_batch: image.dirty_batch(),
      bounds: image.bounds(),
      pass,
      half_step: f64::from(pass.step) * 0.5,
      samples_per_pixel: pass.samples_per_pixel(),
      sample_shift: pass.samples.trailing_zeros() * 2,
      sub_step,
      sub_start_offset: sub_step * 0.5 - 0.5,
    }
  }

  pub(super) fn evaluate_grid_cell(&self, grid_point: Point<u32>) -> Result<bool, Interrupt> {
    let view_pixel = Point::new(grid_point.x * self.pass.step, grid_point.y * self.pass.step);
    let row = self.prepare_row(view_pixel.y);
    self.sample_row_pixel(view_pixel, row)
  }

  pub(super) fn prepare_row(&self, view_y: u32) -> RowContext {
    let render_y = f64::from(self.bounds.origin.y + view_y) + self.half_step;
    let cy = self.context.cartesian_space().transform_y(render_y);
    let indicator_y =
      self.bounds.origin.y + view_y + (self.bounds.size.height - view_y).min(self.pass.step) / 2;
    RowContext { render_y, cy, indicator_y }
  }

  pub(super) fn sample_row_pixel(
    &self,
    view_pixel: Point<u32>,
    row: RowContext,
  ) -> Result<bool, Interrupt> {
    self.context.control().check_interrupt()?;

    let indicator_x = self.bounds.origin.x
      + view_pixel.x
      + (self.bounds.size.width - view_pixel.x).min(self.pass.step) / 2;
    self.context.control().set_current_pixel(Point::new(indicator_x, row.indicator_y));

    let render_x = f64::from(self.bounds.origin.x + view_pixel.x) + self.half_step;
    let (color, escaped) = if self.pass.samples == 1 {
      self.sample_single(render_x, row.cy)?
    } else {
      self.supersample(Point::new(render_x, row.render_y))?
    };

    self.pass.draw_pixel(self.image, view_pixel, color, &self.dirty_batch);
    if self.context.record_samples(1, self.samples_per_pixel) {
      self.dirty_batch.flush();
    }
    Ok(escaped)
  }

  /// Evaluates 4 consecutive pixels along a single-sample (`samples == 1`) scanline row via the
  /// active SIMD batch kernel.
  pub(super) fn sample_row_4(
    &self,
    view_pixel: Point<u32>,
    row: RowContext,
  ) -> Result<(), Interrupt> {
    debug_assert_eq!(self.pass.samples, 1, "sample_row_4 only handles single-sample passes");
    self.context.control().check_interrupt()?;

    let step = self.pass.step;
    let indicator_x =
      self.bounds.origin.x + view_pixel.x + (self.bounds.size.width - view_pixel.x).min(step) / 2;
    self.context.control().set_current_pixel(Point::new(indicator_x, row.indicator_y));

    let space = self.context.cartesian_space();
    let base_x = self.bounds.origin.x + view_pixel.x;
    let points = [
      Point::new(space.transform_x(f64::from(base_x) + self.half_step), row.cy),
      Point::new(space.transform_x(f64::from(base_x + step) + self.half_step), row.cy),
      Point::new(space.transform_x(f64::from(base_x + step * 2) + self.half_step), row.cy),
      Point::new(space.transform_x(f64::from(base_x + step * 3) + self.half_step), row.cy),
    ];
    let iterations = self.escape_time_4(points)?;

    let config = self.context.config();
    for (lane, iter_count) in iterations.into_iter().enumerate() {
      #[expect(clippy::cast_possible_truncation, reason = "lane index is bounded to 0..4")]
      let lane_x = view_pixel.x + (lane as u32) * step;
      let color = config.palette.color(iter_count, config.max_iterations);
      self.pass.draw_pixel(self.image, Point::new(lane_x, view_pixel.y), color, &self.dirty_batch);
    }

    if self.context.record_samples(4, 4) {
      self.dirty_batch.flush();
    }
    Ok(())
  }

  pub(super) fn fill_trapped_cell(&self, grid_point: Point<u32>) {
    self.pass.draw_pixel(
      self.image,
      Point::new(grid_point.x * self.pass.step, grid_point.y * self.pass.step),
      Palette::INTERIOR_COLOR,
      &self.dirty_batch,
    );
  }

  pub(super) fn fill_trapped_interior(&self, inner_grid_rect: Rect<u32>) {
    let step = self.pass.step;
    self.image.fill_rect(
      Rect::new(
        Point::new(inner_grid_rect.origin.x * step, inner_grid_rect.origin.y * step),
        Size::new(inner_grid_rect.size.width * step, inner_grid_rect.size.height * step),
      ),
      Palette::INTERIOR_COLOR,
      &self.dirty_batch,
    );
    self.record_skipped_cells(inner_grid_rect.size.area());
  }

  pub(super) fn record_skipped_cells(&self, skipped_cells: u64) {
    if skipped_cells > 0 && self.context.record_samples(1, skipped_cells * self.samples_per_pixel) {
      self.dirty_batch.flush();
    }
  }

  fn sample_single(&self, render_x: f64, cy: f64) -> Result<(Rgb, bool), Interrupt> {
    let config = self.context.config();
    let point = Point::new(self.context.cartesian_space().transform_x(render_x), cy);
    let iterations = self.escape_time(point)?;
    let color = config.palette.color(iterations, config.max_iterations);
    Ok((color, iterations < config.max_iterations))
  }

  #[expect(clippy::cast_possible_truncation, reason = "shifted channel sum is bounded to 0..=255")]
  fn supersample(&self, render_point: Point<f64>) -> Result<(Rgb, bool), Interrupt> {
    let space = self.context.cartesian_space();
    let factor = self.pass.samples;
    let (start_x, start_y) =
      (render_point.x + self.sub_start_offset, render_point.y + self.sub_start_offset);
    let mut sums = (0u32, 0u32, 0u32);
    let mut any_escaped = false;

    if factor == 2 {
      let cx0 = space.transform_x(start_x);
      let cx1 = space.transform_x(self.sub_step + start_x);
      let cy0 = space.transform_y(start_y);
      let cy1 = space.transform_y(self.sub_step + start_y);
      self.accumulate_batch(
        [Point::new(cx0, cy0), Point::new(cx1, cy0), Point::new(cx0, cy1), Point::new(cx1, cy1)],
        &mut sums,
        &mut any_escaped,
      )?;
    } else {
      for sub_y in 0..factor {
        if factor >= 8 && self.context.check_or_trigger_interrupt() {
          return Err(
            self
              .context
              .control()
              .check_interrupt()
              .expect_err("interrupted supersample must have interrupt flag set"),
          );
        }
        let cy = space.transform_y(f64::from(sub_y) * self.sub_step + start_y);
        for sub_x in (0..factor).step_by(4) {
          let base_x = f64::from(sub_x);
          let points = [
            Point::new(space.transform_x(base_x * self.sub_step + start_x), cy),
            Point::new(space.transform_x((base_x + 1.0) * self.sub_step + start_x), cy),
            Point::new(space.transform_x((base_x + 2.0) * self.sub_step + start_x), cy),
            Point::new(space.transform_x((base_x + 3.0) * self.sub_step + start_x), cy),
          ];
          self.accumulate_batch(points, &mut sums, &mut any_escaped)?;
        }
      }
    }

    let shift = self.sample_shift;
    let half = 1_u32 << (shift - 1);
    Ok((
      Rgb::new(
        ((sums.0 + half) >> shift) as u8,
        ((sums.1 + half) >> shift) as u8,
        ((sums.2 + half) >> shift) as u8,
      ),
      any_escaped,
    ))
  }

  fn accumulate_batch(
    &self,
    points: [Point<f64>; 4],
    sums: &mut (u32, u32, u32),
    any_escaped: &mut bool,
  ) -> Result<(), Interrupt> {
    self.context.control().check_interrupt()?;
    let config = self.context.config();
    for iterations in self.escape_time_4(points)? {
      *any_escaped |= iterations < config.max_iterations;
      let color = config.palette.color(iterations, config.max_iterations);
      sums.0 += u32::from(color.r);
      sums.1 += u32::from(color.g);
      sums.2 += u32::from(color.b);
    }
    Ok(())
  }

  fn escape_time(&self, point: Point<f64>) -> Result<u32, Interrupt> {
    let config = self.context.config();
    self
      .context
      .dispatch()
      .eval_1(config.fractal, point, config.max_iterations, || {
        self.context.check_or_trigger_interrupt()
      })
      .ok_or_else(|| {
        self
          .context
          .control()
          .check_interrupt()
          .expect_err("interrupted escape_time must have interrupt flag set")
      })
  }

  fn escape_time_4(&self, points: [Point<f64>; 4]) -> Result<[u32; 4], Interrupt> {
    let config = self.context.config();
    self
      .context
      .dispatch()
      .eval_4(config.fractal, points, config.max_iterations, || {
        self.context.check_or_trigger_interrupt()
      })
      .ok_or_else(|| {
        self
          .context
          .control()
          .check_interrupt()
          .expect_err("interrupted escape_time_4 must have interrupt flag set")
      })
  }
}

#[cfg(test)]
#[path = "sampler_test.rs"]
mod tests;
