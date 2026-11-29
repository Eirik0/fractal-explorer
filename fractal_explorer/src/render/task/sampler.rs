use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::super::config::RenderConfig;
use super::super::pass::RenderPass;
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::palette::Rgb;
use crate::safe_image::SafeImageView;

const NO_PIXEL: u64 = u64::MAX;

pub mod interrupt {
  pub const NONE: u8 = 0;
  pub const SPLIT: u8 = 1;
  pub const CANCEL: u8 = 2;
}

#[derive(Debug)]
pub struct TaskControl {
  pub interrupt_flag: AtomicU8,
  pub samples_remaining: AtomicU64,
  pub can_split: bool,
  current_pixel: AtomicU64,
}

impl TaskControl {
  pub const fn new(samples_remaining: u64, can_split: bool) -> Self {
    Self {
      interrupt_flag: AtomicU8::new(interrupt::NONE),
      samples_remaining: AtomicU64::new(samples_remaining),
      can_split,
      current_pixel: AtomicU64::new(NO_PIXEL),
    }
  }

  pub fn check_interrupt(&self) -> Result<(), u8> {
    let flag = self.interrupt_flag.load(Ordering::Relaxed);
    if flag == interrupt::NONE { Ok(()) } else { Err(flag) }
  }

  pub fn set_current_pixel(&self, pixel: Point<u32>) {
    let packed = (u64::from(pixel.x) << 32) | u64::from(pixel.y);
    self.current_pixel.store(packed, Ordering::Relaxed);
  }

  #[expect(clippy::cast_possible_truncation)]
  pub fn current_pixel(&self) -> Option<Point<u32>> {
    let packed = self.current_pixel.load(Ordering::Relaxed);
    if packed == NO_PIXEL { None } else { Some(Point::new((packed >> 32) as u32, packed as u32)) }
  }
}

#[derive(Clone, Copy, Debug)]
pub struct PassSampler<'a> {
  config: &'a RenderConfig,
  cartesian_space: CartesianSpace,
  control: &'a TaskControl,
  image: &'a SafeImageView,
  bounds: Rect<u32>,
  pass: RenderPass,
  half_step: f64,
  samples_per_pixel: u64,
  sub_step: f64,
  sub_start_offset: f64,
}

impl<'a> PassSampler<'a> {
  pub fn new(
    config: &'a RenderConfig,
    cartesian_space: CartesianSpace,
    control: &'a TaskControl,
    image: &'a SafeImageView,
    pass: RenderPass,
  ) -> Self {
    let sub_step = 1.0 / f64::from(pass.samples);
    Self {
      config,
      cartesian_space,
      control,
      image,
      bounds: image.bounds(),
      pass,
      half_step: f64::from(pass.step) * 0.5,
      samples_per_pixel: pass.samples_per_pixel(),
      sub_step,
      sub_start_offset: sub_step.mul_add(0.5, -0.5),
    }
  }

  pub fn prepare_row(&self, view_y: u32) -> (f64, f64, u32) {
    let render_y = f64::from(self.bounds.origin.y + view_y) + self.half_step;
    let row_cy = self.cartesian_space.transform_y(render_y);
    let indicator_y = self.bounds.origin.y + view_y + (self.bounds.size.height - view_y).min(self.pass.step) / 2;
    (render_y, row_cy, indicator_y)
  }

  pub fn sample_row_pixel(&self, view_pixel: Point<u32>, render_y: f64, row_cy: f64, indicator_y: u32) -> Result<bool, u8> {
    self.control.check_interrupt()?;

    let indicator_x = self.bounds.origin.x + view_pixel.x + (self.bounds.size.width - view_pixel.x).min(self.pass.step) / 2;
    self.control.set_current_pixel(Point::new(indicator_x, indicator_y));

    let render_x = f64::from(self.bounds.origin.x + view_pixel.x) + self.half_step;
    let (color, escaped) = if self.pass.samples == 1 {
      self.sample_single(render_x, row_cy)
    } else {
      self.supersample(Point::new(render_x, render_y))?
    };

    self.pass.draw_pixel(self.image, view_pixel, color);
    let _ = self.control.samples_remaining.fetch_sub(self.samples_per_pixel, Ordering::Relaxed);
    Ok(escaped)
  }

  pub fn evaluate_grid_cell(&self, grid_point: Point<u32>) -> Result<bool, u8> {
    let view_pixel = Point::new(grid_point.x * self.pass.step, grid_point.y * self.pass.step);
    let (render_y, row_cy, indicator_y) = self.prepare_row(view_pixel.y);
    self.sample_row_pixel(view_pixel, render_y, row_cy, indicator_y)
  }

  pub fn fill_trapped_cell(&self, grid_point: Point<u32>) {
    self.pass.draw_pixel(
      self.image,
      Point::new(grid_point.x * self.pass.step, grid_point.y * self.pass.step),
      Rgb::new(0, 0, 0),
    );
  }

  pub fn fill_trapped_interior(&self, inner_grid_rect: Rect<u32>) {
    let step = self.pass.step;
    self.image.fill_rect(
      Rect::new(
        Point::new(inner_grid_rect.origin.x * step, inner_grid_rect.origin.y * step),
        Size::new(inner_grid_rect.size.width * step, inner_grid_rect.size.height * step),
      ),
      Rgb::new(0, 0, 0),
    );
    self.record_skipped_cells(inner_grid_rect.size.area());
  }

  pub fn record_skipped_cells(&self, skipped_cells: u64) {
    if skipped_cells > 0 {
      let _ = self.control.samples_remaining.fetch_sub(skipped_cells * self.samples_per_pixel, Ordering::Relaxed);
    }
  }

  fn sample_single(&self, render_x: f64, cy: f64) -> (Rgb, bool) {
    let point = Point::new(self.cartesian_space.transform_x(render_x), cy);
    let iterations = self.config.fractal.escape_time(point, self.config.max_iterations);
    let color = self.config.palette.get_color(iterations, self.config.max_iterations);
    (color, iterations < self.config.max_iterations)
  }

  #[expect(clippy::cast_possible_truncation)]
  fn supersample(&self, render_point: Point<f64>) -> Result<(Rgb, bool), u8> {
    let factor = self.pass.samples;
    let (start_x, start_y) = (render_point.x + self.sub_start_offset, render_point.y + self.sub_start_offset);
    let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);
    let mut any_escaped = false;

    for sub_y in 0..factor {
      let cy = self.cartesian_space.transform_y(f64::from(sub_y).mul_add(self.sub_step, start_y));
      for sub_x in 0..factor {
        self.control.check_interrupt()?;

        let cx = self.cartesian_space.transform_x(f64::from(sub_x).mul_add(self.sub_step, start_x));
        let iterations = self.config.fractal.escape_time(Point::new(cx, cy), self.config.max_iterations);
        any_escaped |= iterations < self.config.max_iterations;
        let color = self.config.palette.get_color(iterations, self.config.max_iterations);
        (r_sum, g_sum, b_sum) = (r_sum + u32::from(color.r), g_sum + u32::from(color.g), b_sum + u32::from(color.b));
      }
    }

    let count = factor * factor;
    Ok((Rgb::new((r_sum / count) as u8, (g_sum / count) as u8, (b_sum / count) as u8), any_escaped))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_task_control_current_pixel_packing() {
    let control = TaskControl::new(100, true);
    assert_eq!(control.current_pixel(), None);

    control.set_current_pixel(Point::new(0, 0));
    assert_eq!(control.current_pixel(), Some(Point::new(0, 0)));

    control.set_current_pixel(Point::new(3_840, 2_160));
    assert_eq!(control.current_pixel(), Some(Point::new(3_840, 2_160)));
  }
}
