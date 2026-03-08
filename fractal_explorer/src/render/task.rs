use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::fractals;
use crate::palette::{self, Rgb};
use crate::safe_image::SafeImageView;
use crate::thread_worker::Task;

const FINAL_PASS_INDEX: usize = super::renderer::RENDER_PASS_COUNT - 1;

#[derive(Clone, Copy, Debug)]
pub struct RenderWork {
  pub image: SafeImageView,
  pub start: Point<u32>,
  pub pass_index: usize,
}

impl RenderWork {
  pub const fn new(image: SafeImageView, start: Point<u32>, pass_index: usize) -> Self {
    Self { image, start, pass_index }
  }

  pub const fn split(mut self) -> (Self, Option<Self>) {
    if self.pass_index == FINAL_PASS_INDEX {
      if self.start.y > 0 {
        self.image = self.image.discard_top_rows(self.start.y);
        self.start.y = 0;
      }
      if self.image.bounds().size.height == 1 && self.start.x > 0 {
        self.image = self.image.discard_left_columns(self.start.x);
        self.start.x = 0;
      }
    }

    if self.image.bounds().size.area() == 1 {
      return (self, None);
    }

    let (left, right) = if self.image.is_landscape() { self.split_vertically() } else { self.split_horizontally() };
    (left, Some(right))
  }

  const fn split_vertically(self) -> (Self, Self) {
    let (left, right) = self.image.split_vertically();
    let width = left.bounds().size.width;
    let Point { x, y } = self.start;

    if x < width {
      (Self::new(left, self.start, self.pass_index), Self::new(right, Point::new(0, y), self.pass_index))
    } else {
      (Self::new(left, Point::new(0, y + 1), self.pass_index), Self::new(right, Point::new(x - width, y), self.pass_index))
    }
  }

  const fn split_horizontally(self) -> (Self, Self) {
    let (top, bottom) = self.image.split_horizontally();
    let height = top.bounds().size.height;
    let Point { x, y } = self.start;

    if y < height {
      (Self::new(top, self.start, self.pass_index), Self::new(bottom, Point::new(0, 0), self.pass_index))
    } else {
      (Self::new(top, Point::new(0, 0), self.pass_index + 1), Self::new(bottom, Point::new(x, y - height), self.pass_index))
    }
  }
}
#[derive(Clone, Debug)]
pub struct RenderTask {
  pub work: RenderWork,
  pub cartesian_space: CartesianSpace,
  pub passes: [RenderPass; super::renderer::RENDER_PASS_COUNT],
  pub max_iterations: u32,
  pub is_interrupted: Arc<AtomicBool>,
  pub samples_computed: Arc<AtomicU64>,
}

#[derive(Clone, Copy, Debug)]
pub struct RenderPass {
  pub step: u32,
  pub samples: u32,
}

impl RenderPass {
  pub fn sample_count(self, width: u32, height: u32) -> u64 {
    let pixels = u64::from(width.div_ceil(self.step)) * u64::from(height.div_ceil(self.step));
    pixels * self.samples_per_pixel()
  }

  fn samples_per_pixel(self) -> u64 {
    u64::from(self.samples) * u64::from(self.samples)
  }

  fn draw_pixel(self, image: &SafeImageView, view_pixel: Point<u32>, color: Rgb) {
    if self.step > 1 {
      image.fill_rect(Rect::new(view_pixel, Size::new(self.step, self.step)), color);
    } else {
      image.set_pixel(view_pixel, color);
    }
  }
}

#[derive(Debug, Clone)]
pub enum RenderResult {
  Partial(RenderWork),
  Complete,
}

impl Task for RenderTask {
  type Output = RenderResult;

  fn run(self) -> Self::Output {
    self.render()
  }
}

impl RenderTask {
  fn render(self) -> RenderResult {
    let Rect { origin: Point { x: x0, y: y0 }, size: Size { width, height } } = self.work.image.bounds();

    for (pass_index, &pass) in self.passes.iter().enumerate().skip(self.work.pass_index) {
      let start = if pass_index == self.work.pass_index { self.work.start } else { Point::new(0, 0) };
      for y in (start.y..height).step_by(pass.step as usize) {
        let render_y = f64::from(y0 + y) + f64::from(pass.step) / 2.0;
        let start_x = if y == start.y { start.x } else { 0 };
        for x in (start_x..width).step_by(pass.step as usize) {
          let view_pixel = Point::new(x, y);
          if self.is_interrupted.load(Ordering::Relaxed) {
            return self.partial_result(view_pixel, pass_index);
          }

          self.draw_render_indicator(view_pixel);

          let render_x = f64::from(x0 + x) + f64::from(pass.step) / 2.0;
          let Some(color) = self.compute_color(pass, Point::new(render_x, render_y)) else {
            return self.partial_result(view_pixel, pass_index);
          };
          pass.draw_pixel(&self.work.image, view_pixel, color);

          let _ = self.samples_computed.fetch_add(pass.samples_per_pixel(), Ordering::Relaxed);
        }
      }
    }

    RenderResult::Complete
  }

  fn partial_result(self, current_pixel: Point<u32>, pass_index: usize) -> RenderResult {
    RenderResult::Partial(RenderWork::new(self.work.image, current_pixel, pass_index))
  }

  fn draw_render_indicator(&self, view_pixel: Point<u32>) {
    // TODO: Make this a setting
    let Rgb { r, g, b } = self.work.image.get_pixel(view_pixel);
    let color = Rgb::new(g.wrapping_add(27), b.wrapping_add(37), r.wrapping_add(47));
    self.work.image.fill_rect(Rect::new(view_pixel, Size::new(4, 1)), color);
  }

  fn compute_color(&self, pass: RenderPass, render_point: Point<f64>) -> Option<Rgb> {
    if pass.samples == 1 { Some(self.sample_pixel(render_point)) } else { self.supersample_pixel(render_point, pass.samples) }
  }

  fn sample_pixel(&self, render_point: Point<f64>) -> Rgb {
    let point = Point::new(self.cartesian_space.transform_x(render_point.x), self.cartesian_space.transform_y(render_point.y));
    let iterations = fractals::mandelbrot_escape_time(point, self.max_iterations);
    palette::get_color(iterations, self.max_iterations)
  }

  /// Returns the average color at `render_point`, or `None` if interrupted.
  #[allow(clippy::cast_possible_truncation)]
  fn supersample_pixel(&self, render_point: Point<f64>, factor: u32) -> Option<Rgb> {
    // TODO: consider uniformity check
    let step = 1.0 / f64::from(factor);
    let start_offset = step / 2.0 - 0.5;
    let (start_x, start_y) = (render_point.x + start_offset, render_point.y + start_offset);
    let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);

    for sub_y in 0..factor {
      let cy = self.cartesian_space.transform_y(f64::from(sub_y).mul_add(step, start_y));
      for sub_x in 0..factor {
        if self.is_interrupted.load(Ordering::Relaxed) {
          return None;
        }

        let cx = self.cartesian_space.transform_x(f64::from(sub_x).mul_add(step, start_x));
        let iterations = fractals::mandelbrot_escape_time(Point::new(cx, cy), self.max_iterations);
        let color = palette::get_color(iterations, self.max_iterations);
        (r_sum, g_sum, b_sum) = (r_sum + u32::from(color.r), g_sum + u32::from(color.g), b_sum + u32::from(color.b));
      }
    }

    let count = factor * factor;
    Some(Rgb::new((r_sum / count) as u8, (g_sum / count) as u8, (b_sum / count) as u8))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  mod render_pass {
    use super::*;

    #[test]
    fn sample_count() {
      assert_eq!(RenderPass { step: 10, samples: 1 }.sample_count(100, 100), 100);
      assert_eq!(RenderPass { step: 3, samples: 1 }.sample_count(10, 10), 16);
      assert_eq!(RenderPass { step: 1, samples: 1 }.sample_count(100, 100), 10_000);
      assert_eq!(RenderPass { step: 1, samples: 2 }.sample_count(100, 100), 40_000);
      assert_eq!(RenderPass { step: 1, samples: 64 }.sample_count(3840, 2160), 33_973_862_400);
    }
  }

  mod render_work {
    use super::*;
    use crate::safe_image::SafeImage;

    fn check_work(work: &RenderWork, bounds: Rect<u32>, start: Point<u32>, pass_index: usize) {
      assert_eq!(work.image.bounds(), bounds);
      assert_eq!(work.start, start);
      assert_eq!(work.pass_index, pass_index);
    }

    #[test]
    fn split_horizontal() {
      let image = SafeImage::new(Size::new(10, 20));
      let work = RenderWork::new(image.as_view(), Point::new(4, 4), 1);

      let (top, bottom) = work.split();
      let bottom = bottom.expect("expected split");

      check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(4, 4), 1);
      check_work(&bottom, Rect::new(Point::new(0, 10), Size::new(10, 10)), Point::new(0, 0), 1);
    }

    #[test]
    fn split_vertical() {
      let image = SafeImage::new(Size::new(20, 10));
      let work = RenderWork::new(image.as_view(), Point::new(9, 9), 1);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(9, 9), 1);
      check_work(&right, Rect::new(Point::new(10, 0), Size::new(10, 10)), Point::new(0, 9), 1);
    }

    #[test]
    fn split_horizontal_top_half_complete() {
      let image = SafeImage::new(Size::new(10, 20));
      let work = RenderWork::new(image.as_view(), Point::new(0, 10), 1);

      let (top, bottom) = work.split();
      let bottom = bottom.expect("expected split");

      check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 0), 2);
      check_work(&bottom, Rect::new(Point::new(0, 10), Size::new(10, 10)), Point::new(0, 0), 1);
    }

    #[test]
    fn split_vertical_row_almost_complete() {
      let image = SafeImage::new(Size::new(20, 10));
      let work = RenderWork::new(image.as_view(), Point::new(19, 1), 1);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 2), 1);
      check_work(&right, Rect::new(Point::new(10, 0), Size::new(10, 10)), Point::new(9, 1), 1);
    }

    #[test]
    fn split_horizontal_final_pass_top_half_complete() {
      let image = SafeImage::new(Size::new(10, 20));
      let work = RenderWork::new(image.as_view(), Point::new(0, 10), FINAL_PASS_INDEX);

      let (top, bottom) = work.split();
      let bottom = bottom.expect("expected split");

      check_work(&top, Rect::new(Point::new(0, 10), Size::new(5, 10)), Point::new(0, 0), FINAL_PASS_INDEX);
      check_work(&bottom, Rect::new(Point::new(5, 10), Size::new(5, 10)), Point::new(0, 0), FINAL_PASS_INDEX);
    }

    #[test]
    fn split_vertical_final_pass_top_row_complete() {
      let image = SafeImage::new(Size::new(20, 10));
      let work = RenderWork::new(image.as_view(), Point::new(1, 1), FINAL_PASS_INDEX);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(0, 1), Size::new(10, 9)), Point::new(1, 0), FINAL_PASS_INDEX);
      check_work(&right, Rect::new(Point::new(10, 1), Size::new(10, 9)), Point::new(0, 0), FINAL_PASS_INDEX);
    }

    #[test]
    fn split_horizontal_final_pass_two_pixels_remaining() {
      let image = SafeImage::new(Size::new(10, 10));
      let work = RenderWork::new(image.as_view(), Point::new(8, 9), FINAL_PASS_INDEX);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(8, 9), Size::new(1, 1)), Point::new(0, 0), FINAL_PASS_INDEX);
      check_work(&right, Rect::new(Point::new(9, 9), Size::new(1, 1)), Point::new(0, 0), FINAL_PASS_INDEX);
    }

    #[test]
    fn split_single_pixel() {
      let image = SafeImage::new(Size::new(1, 1));
      let work = RenderWork::new(image.as_view(), Point::new(0, 0), 0);

      let (left, right) = work.split();

      check_work(&left, Rect::new(Point::new(0, 0), Size::new(1, 1)), Point::new(0, 0), 0);
      assert!(right.is_none());
    }
  }
}
