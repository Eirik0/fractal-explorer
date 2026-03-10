use super::pass::{FINAL_PASS_INDEX, PASSES};
use crate::cartesian_space::Point;
use crate::safe_image::SafeImageView;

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

  pub fn count_remaining_samples(&self) -> u64 {
    let size = self.image.bounds().size;
    PASSES[self.pass_index].samples_remaining(self.start, size)
      + PASSES[self.pass_index + 1..].iter().map(|p| p.samples_remaining(Point::new(0, 0), size)).sum::<u64>()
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

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cartesian_space::{Point, Rect, Size};
  use crate::render::pass::FINAL_PASS_INDEX;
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
    let samples_remaining = work.count_remaining_samples();

    let (top, bottom) = work.split();
    let bottom = bottom.expect("expected split");

    check_work(&top, Rect::new(Point::new(0, 10), Size::new(5, 10)), Point::new(0, 0), FINAL_PASS_INDEX);
    check_work(&bottom, Rect::new(Point::new(5, 10), Size::new(5, 10)), Point::new(0, 0), FINAL_PASS_INDEX);
    assert_eq!(samples_remaining, top.count_remaining_samples() + bottom.count_remaining_samples());
  }

  #[test]
  fn split_vertical_final_pass_top_row_complete() {
    let image = SafeImage::new(Size::new(20, 10));
    let work = RenderWork::new(image.as_view(), Point::new(1, 1), FINAL_PASS_INDEX);
    let samples_remaining = work.count_remaining_samples();

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(0, 1), Size::new(10, 9)), Point::new(1, 0), FINAL_PASS_INDEX);
    check_work(&right, Rect::new(Point::new(10, 1), Size::new(10, 9)), Point::new(0, 0), FINAL_PASS_INDEX);
    assert_eq!(samples_remaining, left.count_remaining_samples() + right.count_remaining_samples());
  }

  #[test]
  fn split_horizontal_final_pass_two_pixels_remaining() {
    let image = SafeImage::new(Size::new(10, 10));
    let work = RenderWork::new(image.as_view(), Point::new(8, 9), FINAL_PASS_INDEX);
    let samples_remaining = work.count_remaining_samples();

    let (left, right) = work.split();
    let right = right.expect("expected split");

    check_work(&left, Rect::new(Point::new(8, 9), Size::new(1, 1)), Point::new(0, 0), FINAL_PASS_INDEX);
    check_work(&right, Rect::new(Point::new(9, 9), Size::new(1, 1)), Point::new(0, 0), FINAL_PASS_INDEX);
    assert_eq!(samples_remaining, left.count_remaining_samples() + right.count_remaining_samples());
  }

  #[test]
  fn split_single_pixel() {
    let image = SafeImage::new(Size::new(1, 1));
    let work = RenderWork::new(image.as_view(), Point::new(0, 0), 0);
    let samples_remaining = work.count_remaining_samples();

    let (left, right) = work.split();

    check_work(&left, Rect::new(Point::new(0, 0), Size::new(1, 1)), Point::new(0, 0), 0);
    assert!(right.is_none());
    assert_eq!(samples_remaining, left.count_remaining_samples());
  }

  #[test]
  fn split_samples_remaining_conserved() {
    let image = SafeImage::new(Size::new(100, 100));
    let work = RenderWork::new(image.as_view(), Point::new(0, 0), 0);
    let initial_samples = work.count_remaining_samples();

    let (left, right) = work.split();
    let right = right.expect("expected split");

    // The number of samples can increase slightly after a split due to division rounding.
    assert!(left.count_remaining_samples() + right.count_remaining_samples() >= initial_samples);
  }
}
