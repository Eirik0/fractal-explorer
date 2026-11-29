use std::sync::Arc;

use super::super::config::RenderConfig;
use super::super::pass::{FINAL_PASS_INDEX, PASSES};
use super::sampler::{PassSampler, TaskControl, interrupt};
use super::{RenderResult, RenderWork};
use crate::cartesian_space::{CartesianSpace, Point};
use crate::safe_image::SafeImageView;

#[derive(Debug)]
pub struct ScanlineWork {
  image: SafeImageView,
  start: Point<u32>,
  pass_index: usize,
}

impl ScanlineWork {
  pub const fn new(image: SafeImageView, start: Point<u32>, pass_index: usize) -> Self {
    Self { image, start, pass_index }
  }

  pub const fn image(&self) -> &SafeImageView {
    &self.image
  }

  pub fn count_remaining_samples(&self) -> u64 {
    let size = self.image.bounds().size;
    PASSES[self.pass_index].samples_remaining(self.start, size)
      + PASSES[self.pass_index + 1..].iter().map(|p| p.samples_remaining(Point::new(0, 0), size)).sum::<u64>()
  }

  fn split(mut self) -> (Self, Option<Self>) {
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

    if self.image.bounds().size.area() <= 1 {
      return (self, None);
    }

    let (left, right) = if self.image.is_landscape() { self.split_vertically() } else { self.split_horizontally() };
    (left, Some(right))
  }

  fn split_vertically(self) -> (Self, Self) {
    let Self { image, start: Point { x, y }, pass_index } = self;
    let step = PASSES[pass_index].step;
    let (left, right) = image.split_vertically();
    let width = left.bounds().size.width;
    let height = left.bounds().size.height;

    if x < width {
      (Self::new(left, Point::new(x, y), pass_index), Self::new(right, Point::new(0, y), pass_index))
    } else {
      let next_y = y.saturating_add(step);
      let left_work = if next_y < height {
        Self::new(left, Point::new(0, next_y), pass_index)
      } else {
        Self::new(left, Point::new(0, 0), pass_index + 1)
      };
      (left_work, Self::new(right, Point::new(x - width, y), pass_index))
    }
  }

  fn split_horizontally(self) -> (Self, Self) {
    let Self { image, start: Point { x, y }, pass_index } = self;
    let (top, bottom) = image.split_horizontally();
    let height = top.bounds().size.height;

    if y < height {
      (Self::new(top, Point::new(x, y), pass_index), Self::new(bottom, Point::new(0, 0), pass_index))
    } else {
      (Self::new(top, Point::new(0, 0), pass_index + 1), Self::new(bottom, Point::new(x, y - height), pass_index))
    }
  }
}

#[derive(Debug)]
pub struct ScanlineTask {
  pub config: RenderConfig,
  pub work: ScanlineWork,
  pub cartesian_space: CartesianSpace,
  pub control: Arc<TaskControl>,
}

impl ScanlineTask {
  pub fn run(self) -> RenderResult {
    let size = self.work.image.bounds().size;
    let width = size.width;
    let height = size.height;

    for (pass_index, &pass) in PASSES.iter().enumerate().skip(self.work.pass_index) {
      let sampler = PassSampler::new(&self.config, self.cartesian_space, &self.control, &self.work.image, pass);
      let start = if pass_index == self.work.pass_index { self.work.start } else { Point::new(0, 0) };

      for y in (start.y..height).step_by(pass.step as usize) {
        let (render_y, row_cy, indicator_y) = sampler.prepare_row(y);
        let start_x = if y == start.y { start.x } else { 0 };
        for x in (start_x..width).step_by(pass.step as usize) {
          let view_pixel = Point::new(x, y);
          if let Err(flag) = sampler.sample_row_pixel(view_pixel, render_y, row_cy, indicator_y) {
            return self.result_from_interrupt(flag, view_pixel, pass_index);
          }
        }
      }
    }

    RenderResult::Complete
  }

  fn result_from_interrupt(self, flag: u8, current_pixel: Point<u32>, pass_index: usize) -> RenderResult {
    if flag == interrupt::CANCEL {
      return RenderResult::Cancelled;
    }
    let work = ScanlineWork::new(self.work.image, current_pixel, pass_index);
    let (left_work, right_work) = work.split();
    RenderResult::split(RenderWork::Scanline { work: left_work }, right_work.map(|work| RenderWork::Scanline { work }))
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use super::*;
  use crate::cartesian_space::{Point, Rect, Size};
  use crate::render::pass::FINAL_PASS_INDEX;
  use crate::safe_image::SafeImage;

  fn check_work(work: &ScanlineWork, bounds: Rect<u32>, start: Point<u32>, pass_index: usize) {
    assert_eq!(work.image.bounds(), bounds);
    assert_eq!(work.start, start);
    assert_eq!(work.pass_index, pass_index);
  }

  #[test]
  fn split_horizontal() {
    let image = Arc::new(SafeImage::new(Size::new(10, 20)));
    let work = ScanlineWork::new(image.as_view(), Point::new(4, 4), 4);

    let (top, bottom) = work.split();
    let bottom = bottom.expect("expected split");

    check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(4, 4), 4);
    check_work(&bottom, Rect::new(Point::new(0, 10), Size::new(10, 10)), Point::new(0, 0), 4);
  }

  #[test]
  fn split_vertical() {
    let image = Arc::new(SafeImage::new(Size::new(20, 10)));
    let work = ScanlineWork::new(image.as_view(), Point::new(9, 9), 4);

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(9, 9), 4);
    check_work(&right, Rect::new(Point::new(10, 0), Size::new(10, 10)), Point::new(0, 9), 4);
  }

  #[test]
  fn split_horizontal_top_half_complete() {
    let image = Arc::new(SafeImage::new(Size::new(10, 20)));
    let work = ScanlineWork::new(image.as_view(), Point::new(0, 10), 4);

    let (top, bottom) = work.split();
    let bottom = bottom.expect("expected split");

    check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 0), 5);
    check_work(&bottom, Rect::new(Point::new(0, 10), Size::new(10, 10)), Point::new(0, 0), 4);
  }

  #[test]
  fn split_vertical_row_almost_complete_unit_step() {
    let image = Arc::new(SafeImage::new(Size::new(20, 10)));
    let work = ScanlineWork::new(image.as_view(), Point::new(19, 1), 4);

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 2), 4);
    check_work(&right, Rect::new(Point::new(10, 0), Size::new(10, 10)), Point::new(9, 1), 4);
  }

  #[test]
  fn split_vertical_subsampling_advances_by_pass_step() {
    let image = Arc::new(SafeImage::new(Size::new(64, 32)));
    let work = ScanlineWork::new(image.as_view(), Point::new(48, 0), 1);

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(0, 0), Size::new(32, 32)), Point::new(0, 16), 1);
    check_work(&right, Rect::new(Point::new(32, 0), Size::new(32, 32)), Point::new(16, 0), 1);
  }

  #[test]
  fn split_vertical_last_row_completes_pass() {
    let image = Arc::new(SafeImage::new(Size::new(20, 10)));
    let work = ScanlineWork::new(image.as_view(), Point::new(15, 9), 7);

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 0), 8);
    check_work(&right, Rect::new(Point::new(10, 0), Size::new(10, 10)), Point::new(5, 9), 7);
    assert!(left.count_remaining_samples() > 0);
    assert!(right.count_remaining_samples() > 0);
  }

  #[test]
  fn split_horizontal_final_pass_top_half_complete() {
    let image = Arc::new(SafeImage::new(Size::new(10, 20)));
    let work = ScanlineWork::new(image.as_view(), Point::new(0, 10), FINAL_PASS_INDEX);
    let samples_remaining = work.count_remaining_samples();

    let (top, bottom) = work.split();
    let bottom = bottom.expect("expected split");

    check_work(&top, Rect::new(Point::new(0, 10), Size::new(5, 10)), Point::new(0, 0), FINAL_PASS_INDEX);
    check_work(&bottom, Rect::new(Point::new(5, 10), Size::new(5, 10)), Point::new(0, 0), FINAL_PASS_INDEX);
    assert_eq!(samples_remaining, top.count_remaining_samples() + bottom.count_remaining_samples());
  }

  #[test]
  fn split_vertical_final_pass_top_row_complete() {
    let image = Arc::new(SafeImage::new(Size::new(20, 10)));
    let work = ScanlineWork::new(image.as_view(), Point::new(1, 1), FINAL_PASS_INDEX);
    let samples_remaining = work.count_remaining_samples();

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(0, 1), Size::new(10, 9)), Point::new(1, 0), FINAL_PASS_INDEX);
    check_work(&right, Rect::new(Point::new(10, 1), Size::new(10, 9)), Point::new(0, 0), FINAL_PASS_INDEX);
    assert_eq!(samples_remaining, left.count_remaining_samples() + right.count_remaining_samples());
  }

  #[test]
  fn split_horizontal_final_pass_two_pixels_remaining() {
    let image = Arc::new(SafeImage::new(Size::new(10, 10)));
    let work = ScanlineWork::new(image.as_view(), Point::new(8, 9), FINAL_PASS_INDEX);
    let samples_remaining = work.count_remaining_samples();

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(8, 9), Size::new(1, 1)), Point::new(0, 0), FINAL_PASS_INDEX);
    check_work(&right, Rect::new(Point::new(9, 9), Size::new(1, 1)), Point::new(0, 0), FINAL_PASS_INDEX);
    assert_eq!(samples_remaining, left.count_remaining_samples() + right.count_remaining_samples());
  }

  #[test]
  fn split_single_pixel() {
    let image = Arc::new(SafeImage::new(Size::new(1, 1)));
    let work = ScanlineWork::new(image.as_view(), Point::new(0, 0), 0);
    let samples_remaining = work.count_remaining_samples();

    let (left, right) = work.split();

    check_work(&left, Rect::new(Point::new(0, 0), Size::new(1, 1)), Point::new(0, 0), 0);
    assert!(right.is_none());
    assert_eq!(samples_remaining, left.count_remaining_samples());
  }

  #[test]
  fn split_samples_remaining_conserved() {
    let image = Arc::new(SafeImage::new(Size::new(100, 100)));
    let work = ScanlineWork::new(image.as_view(), Point::new(0, 0), 0);
    let initial_samples = work.count_remaining_samples();

    let (left, right) = work.split();
    let right = right.expect("expected split");

    // The number of samples can increase slightly after a split due to division rounding.
    assert!(left.count_remaining_samples() + right.count_remaining_samples() >= initial_samples);
  }
}
