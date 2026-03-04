use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::fractals;
use crate::palette::{self, Rgb};
use crate::safe_image::SafeImageView;
use crate::thread_worker::Task;

// TODO remove this constant - replace with FINAL_PASS_INDEX = renderer::RENDER_PASS_COUNT - 1
pub const RENDER_PASS_COUNT: usize = 9;

#[derive(Clone, Copy, Debug)]
pub struct RenderWork {
  pub sub_image: SafeImageView,
  // TODO: we don't need the cartesian space
  pub cartesian_space: CartesianSpace,
  pub start_pixel: Point<u32>,
  pub pass_index: usize,
}

impl RenderWork {
  pub const fn new(
    sub_image: SafeImageView,
    cartesian_space: CartesianSpace,
    start_pixel: Point<u32>,
    pass_index: usize,
  ) -> Self {
    Self { sub_image, cartesian_space, start_pixel, pass_index }
  }

  pub const fn split(mut self) -> (Self, Option<Self>) {
    if self.pass_index == RENDER_PASS_COUNT - 1 {
      if self.start_pixel.y > 0 {
        self.sub_image = self.sub_image.discard_top_rows(self.start_pixel.y);
        self.start_pixel.y = 0;
      }
      if self.sub_image.bounds().size.height == 1 && self.start_pixel.x > 0 {
        self.sub_image = self.sub_image.discard_left_columns(self.start_pixel.x);
        self.start_pixel.x = 0;
      }
    }

    if self.sub_image.bounds().size.area() == 1 {
      return (self, None);
    }

    let (left, right) = if self.sub_image.is_landscape() { self.split_vertically() } else { self.split_horizontally() };
    (left, Some(right))
  }

  const fn split_vertically(self) -> (Self, Self) {
    let (left, right) = self.sub_image.split_vertically();
    let split_width = left.bounds().size.width;

    if self.start_pixel.x < split_width {
      (
        Self { sub_image: left, start_pixel: self.start_pixel, ..self },
        Self { sub_image: right, start_pixel: Point::new(0, self.start_pixel.y), ..self },
      )
    } else {
      (
        Self { sub_image: left, start_pixel: Point::new(0, self.start_pixel.y + 1), ..self },
        Self { sub_image: right, start_pixel: Point::new(self.start_pixel.x - split_width, self.start_pixel.y), ..self },
      )
    }
  }

  const fn split_horizontally(self) -> (Self, Self) {
    let (top, bottom) = self.sub_image.split_horizontally();
    let split_height = top.bounds().size.height;

    if self.start_pixel.y < split_height {
      (
        Self { sub_image: top, start_pixel: self.start_pixel, ..self },
        Self { sub_image: bottom, start_pixel: Point::new(0, 0), ..self },
      )
    } else {
      (
        Self { sub_image: top, start_pixel: Point::new(0, 0), pass_index: self.pass_index + 1, ..self },
        Self { sub_image: bottom, start_pixel: Point::new(self.start_pixel.x, self.start_pixel.y - split_height), ..self },
      )
    }
  }
}
#[derive(Clone, Debug)]
pub struct RenderTask {
  pub work: RenderWork,
  pub max_iterations: u32,
  pub passes: [RenderPass; RENDER_PASS_COUNT],
  pub is_interrupted: Arc<AtomicBool>,
  pub samples_computed: Arc<AtomicU64>,
}

#[derive(Clone, Copy, Debug)]
pub enum RenderPass {
  Subsample { step: u32 },
  Normal,
  Supersample { factor: u32 },
}

impl RenderPass {
  pub fn sample_count(self, width: u32, height: u32) -> u64 {
    match self {
      Self::Subsample { step } => u64::from(width.div_ceil(step) * height.div_ceil(step)),
      Self::Normal => u64::from(width * height),
      Self::Supersample { factor } => {
        let factor = u64::from(factor);
        u64::from(width * height) * factor * factor
      }
    }
  }
}

#[derive(Debug, Clone)]
pub enum RenderResult {
  Complete,
  Partial(RenderWork),
}

impl Task for RenderTask {
  type Output = RenderResult;

  fn run(self) -> Self::Output {
    self.render()
  }
}

impl RenderTask {
  fn render(self) -> RenderResult {
    let Rect { origin: Point { x: x0, y: y0 }, size: Size { width, height } } = self.work.sub_image.bounds();
    let Point { x: mut start_x, y: mut start_y } = self.work.start_pixel;

    for (pass_index, &pass) in self.passes.iter().enumerate().skip(self.work.pass_index) {
      let step = if let RenderPass::Subsample { step } = pass { step } else { 1 };
      let half_step = f64::from(step) / 2.0;
      for y in (start_y..height).step_by(step as usize) {
        let image_y = f64::from(y0 + y);
        for x in (start_x..width).step_by(step as usize) {
          if self.is_interrupted.load(Ordering::Relaxed) {
            return self.partial_result(Point::new(x, y), pass_index);
          }

          // TODO: Make this a setting
          let Rgb { r, g, b } = self.work.sub_image.get_pixel(Point::new(x, y));
          let temp_color = Rgb::new(g.wrapping_add(27), b.wrapping_add(37), r.wrapping_add(47));
          self.work.sub_image.fill_rect(Rect::new(Point::new(x, y), Size::new(4, 1)), temp_color);

          let image_x = f64::from(x0 + x);
          let color = match pass {
            RenderPass::Subsample { .. } | RenderPass::Normal => {
              let point = Point::new(
                self.work.cartesian_space.transform_x(image_x + half_step),
                self.work.cartesian_space.transform_y(image_y + half_step),
              );
              let iterations = fractals::mandelbrot_escape_time(point, self.max_iterations);
              palette::get_color(iterations, self.max_iterations)
            }
            RenderPass::Supersample { factor } => match self.supersample_pixel(Point::new(image_x, image_y), factor) {
              Some(color) => color,
              None => return self.partial_result(Point::new(x, y), pass_index),
            },
          };

          let samples_computed = if let RenderPass::Supersample { factor } = pass { factor * factor } else { 1 };
          self.samples_computed.fetch_add(u64::from(samples_computed), Ordering::Relaxed);

          if step == 1 {
            self.work.sub_image.set_pixel(Point::new(x, y), color);
          } else {
            self.work.sub_image.fill_rect(Rect::new(Point::new(x, y), Size::new(step, step)), color);
          }
        }
        start_x = 0;
      }
      start_y = 0;
      start_x = 0;
    }

    RenderResult::Complete
  }

  fn partial_result(self, current_pixel: Point<u32>, pass_index: usize) -> RenderResult {
    RenderResult::Partial(RenderWork { start_pixel: current_pixel, pass_index, ..self.work })
  }

  /// Returns the average color at `point`, or `None` if interrupted.
  #[allow(clippy::cast_possible_truncation)]
  fn supersample_pixel(&self, point: Point<f64>, factor: u32) -> Option<Rgb> {
    // TODO: consider uniformity check
    let step = 1.0 / f64::from(factor);
    let half_step = step / 2.0;
    let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);

    for sub_y in 0..factor {
      let cy = self.work.cartesian_space.transform_y(f64::from(sub_y).mul_add(step, point.y + half_step));
      for sub_x in 0..factor {
        if self.is_interrupted.load(Ordering::Relaxed) {
          return None;
        }

        let cx = self.work.cartesian_space.transform_x(f64::from(sub_x).mul_add(step, point.x + half_step));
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
      assert_eq!(RenderPass::Subsample { step: 10 }.sample_count(100, 100), 100);
      assert_eq!(RenderPass::Subsample { step: 3 }.sample_count(10, 10), 16);
      assert_eq!(RenderPass::Normal.sample_count(100, 100), 10_000);
      assert_eq!(RenderPass::Supersample { factor: 2 }.sample_count(100, 100), 40_000);
      assert_eq!(RenderPass::Supersample { factor: 64 }.sample_count(3840, 2160), 33_973_862_400);
    }
  }

  mod render_work {
    use super::*;
    use crate::safe_image::SafeImage;

    fn cartesian_space() -> CartesianSpace {
      CartesianSpace::new(Size::new(20, 20), Rect::new(Point::new(0.0, 0.0), Size::new(1.0, 1.0)))
    }

    fn check_work(work: &RenderWork, bounds: Rect<u32>, start_pixel: Point<u32>, pass_index: usize) {
      assert_eq!(work.sub_image.bounds(), bounds);
      assert_eq!(work.start_pixel, start_pixel);
      assert_eq!(work.pass_index, pass_index);
    }

    #[test]
    fn split_horizontal() {
      let image = SafeImage::new(Size::new(10, 20));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(4, 4), 1);

      let (top, bottom) = work.split();
      let bottom = bottom.expect("expected split");

      check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(4, 4), 1);
      check_work(&bottom, Rect::new(Point::new(0, 10), Size::new(10, 10)), Point::new(0, 0), 1);
    }

    #[test]
    fn split_vertical() {
      let image = SafeImage::new(Size::new(20, 10));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(9, 9), 1);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(9, 9), 1);
      check_work(&right, Rect::new(Point::new(10, 0), Size::new(10, 10)), Point::new(0, 9), 1);
    }

    #[test]
    fn split_horizontal_top_half_complete() {
      let image = SafeImage::new(Size::new(10, 20));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(0, 10), 1);

      let (top, bottom) = work.split();
      let bottom = bottom.expect("expected split");

      check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 0), 2);
      check_work(&bottom, Rect::new(Point::new(0, 10), Size::new(10, 10)), Point::new(0, 0), 1);
    }

    #[test]
    fn split_vertical_row_almost_complete() {
      let image = SafeImage::new(Size::new(20, 10));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(19, 1), 1);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 2), 1);
      check_work(&right, Rect::new(Point::new(10, 0), Size::new(10, 10)), Point::new(9, 1), 1);
    }

    #[test]
    fn split_horizontal_final_pass_top_half_complete() {
      let image = SafeImage::new(Size::new(10, 20));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(0, 10), RENDER_PASS_COUNT - 1);

      let (top, bottom) = work.split();
      let bottom = bottom.expect("expected split");

      check_work(&top, Rect::new(Point::new(0, 10), Size::new(5, 10)), Point::new(0, 0), RENDER_PASS_COUNT - 1);
      check_work(&bottom, Rect::new(Point::new(5, 10), Size::new(5, 10)), Point::new(0, 0), RENDER_PASS_COUNT - 1);
    }

    #[test]
    fn split_vertical_final_pass_top_row_complete() {
      let image = SafeImage::new(Size::new(20, 10));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(1, 1), RENDER_PASS_COUNT - 1);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(0, 1), Size::new(10, 9)), Point::new(1, 0), RENDER_PASS_COUNT - 1);
      check_work(&right, Rect::new(Point::new(10, 1), Size::new(10, 9)), Point::new(0, 0), RENDER_PASS_COUNT - 1);
    }

    #[test]
    fn split_horizontal_final_pass_two_pixels_remaining() {
      let image = SafeImage::new(Size::new(10, 10));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(8, 9), RENDER_PASS_COUNT - 1);

      let (left, right) = work.split();
      let right = right.expect("expected split");

      check_work(&left, Rect::new(Point::new(8, 9), Size::new(1, 1)), Point::new(0, 0), RENDER_PASS_COUNT - 1);
      check_work(&right, Rect::new(Point::new(9, 9), Size::new(1, 1)), Point::new(0, 0), RENDER_PASS_COUNT - 1);
    }

    #[test]
    fn split_single_pixel() {
      let image = SafeImage::new(Size::new(1, 1));
      let work = RenderWork::new(image.as_view(), cartesian_space(), Point::new(0, 0), 0);

      let (left, right) = work.split();

      check_work(&left, Rect::new(Point::new(0, 0), Size::new(1, 1)), Point::new(0, 0), 0);
      assert!(right.is_none());
    }
  }
}
