use std::sync::Arc;

use fractal_core::{Point, Rect, SafeImage, Size};

use super::super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;

const DEFAULT_FINAL_PASS: usize = PassMask::DEFAULT.last_pass();
const PASS_1X_INDEX: usize = pass_mask(1, 1).first_pass();
const PASS_4X_INDEX: usize = pass_mask(1, 2).first_pass();
const PASS_16X_INDEX: usize = pass_mask(1, 4).first_pass();
const PASS_STEP_32_INDEX: usize = pass_mask(32, 1).first_pass();
const PASS_STEP_16_INDEX: usize = pass_mask(16, 1).first_pass();

fn check_work(work: &ScanlineWork, bounds: Rect<u32>, start: Point<u32>, pass_index: usize) {
  assert_eq!(work.image.bounds(), bounds);
  assert_eq!(work.start, start);
  assert_eq!(work.pass_index, pass_index);
}

#[test]
fn split_horizontal() {
  let image = Arc::new(SafeImage::new(Size::new(10, 20)));
  let work = ScanlineWork::new(image.as_view(), Point::new(4, 4), PASS_1X_INDEX);

  let (top, bottom) = work.split(PassMask::DEFAULT);
  let bottom = bottom.unwrap();

  check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(4, 4), PASS_1X_INDEX);
  check_work(
    &bottom,
    Rect::new(Point::new(0, 10), Size::new(10, 10)),
    Point::new(0, 0),
    PASS_1X_INDEX,
  );
}

#[test]
fn split_vertical() {
  let image = Arc::new(SafeImage::new(Size::new(20, 10)));
  let work = ScanlineWork::new(image.as_view(), Point::new(9, 9), PASS_1X_INDEX);

  let (left, right) = work.split(PassMask::DEFAULT);
  let right = right.unwrap();

  check_work(
    &left,
    Rect::new(Point::new(0, 0), Size::new(10, 10)),
    Point::new(9, 9),
    PASS_1X_INDEX,
  );
  check_work(
    &right,
    Rect::new(Point::new(10, 0), Size::new(10, 10)),
    Point::new(0, 9),
    PASS_1X_INDEX,
  );
}

#[test]
fn split_horizontal_top_half_complete() {
  let image = Arc::new(SafeImage::new(Size::new(10, 20)));
  let work = ScanlineWork::new(image.as_view(), Point::new(0, 10), PASS_1X_INDEX);

  let (top, bottom) = work.split(PassMask::DEFAULT);
  let bottom = bottom.unwrap();

  check_work(&top, Rect::new(Point::new(0, 0), Size::new(10, 10)), Point::new(0, 0), PASS_4X_INDEX);
  check_work(
    &bottom,
    Rect::new(Point::new(0, 10), Size::new(10, 10)),
    Point::new(0, 0),
    PASS_1X_INDEX,
  );
}

#[test]
fn split_vertical_row_almost_complete_unit_step() {
  let image = Arc::new(SafeImage::new(Size::new(20, 10)));
  let work = ScanlineWork::new(image.as_view(), Point::new(19, 1), PASS_1X_INDEX);

  let (left, right) = work.split(PassMask::DEFAULT);
  let right = right.unwrap();

  check_work(
    &left,
    Rect::new(Point::new(0, 0), Size::new(10, 10)),
    Point::new(0, 2),
    PASS_1X_INDEX,
  );
  check_work(
    &right,
    Rect::new(Point::new(10, 0), Size::new(10, 10)),
    Point::new(9, 1),
    PASS_1X_INDEX,
  );
}

#[test]
fn split_vertical_subsampling_advances_by_pass_step_on_tile_boundaries() {
  let image = Arc::new(SafeImage::new(Size::new(128, 64)));
  let work = ScanlineWork::new(image.as_view(), Point::new(80, 0), PASS_STEP_16_INDEX);

  let (left, right) = work.split(PassMask::DEFAULT);
  let right = right.unwrap();

  check_work(
    &left,
    Rect::new(Point::new(0, 0), Size::new(64, 64)),
    Point::new(0, 16),
    PASS_STEP_16_INDEX,
  );
  check_work(
    &right,
    Rect::new(Point::new(64, 0), Size::new(64, 64)),
    Point::new(16, 0),
    PASS_STEP_16_INDEX,
  );

  let work_32 = ScanlineWork::new(image.as_view(), Point::new(96, 0), PASS_STEP_32_INDEX);
  let (left_32, right_32) = work_32.split(PassMask::DEFAULT);
  let right_32 = right_32.unwrap();
  check_work(
    &left_32,
    Rect::new(Point::new(0, 0), Size::new(64, 64)),
    Point::new(0, 32),
    PASS_STEP_32_INDEX,
  );
  check_work(
    &right_32,
    Rect::new(Point::new(64, 0), Size::new(64, 64)),
    Point::new(32, 0),
    PASS_STEP_32_INDEX,
  );
}

#[test]
fn split_vertical_last_row_completes_pass() {
  let image = Arc::new(SafeImage::new(Size::new(20, 10)));
  let work = ScanlineWork::new(image.as_view(), Point::new(15, 9), PASS_16X_INDEX);

  let (left, right) = work.split(PassMask::DEFAULT);
  let right = right.unwrap();

  check_work(
    &left,
    Rect::new(Point::new(0, 0), Size::new(10, 10)),
    Point::new(0, 0),
    DEFAULT_FINAL_PASS,
  );
  check_work(
    &right,
    Rect::new(Point::new(10, 0), Size::new(10, 10)),
    Point::new(5, 9),
    PASS_16X_INDEX,
  );
  assert!(left.count_remaining_samples(PassMask::DEFAULT) > 0);
  assert!(right.count_remaining_samples(PassMask::DEFAULT) > 0);
}

#[test]
fn split_horizontal_final_pass_top_half_complete() {
  let image = Arc::new(SafeImage::new(Size::new(10, 20)));
  let work = ScanlineWork::new(image.as_view(), Point::new(0, 10), DEFAULT_FINAL_PASS);
  let samples_remaining = work.count_remaining_samples(PassMask::DEFAULT);

  let (top, bottom) = work.split(PassMask::DEFAULT);
  let bottom = bottom.unwrap();

  check_work(
    &top,
    Rect::new(Point::new(0, 10), Size::new(5, 10)),
    Point::new(0, 0),
    DEFAULT_FINAL_PASS,
  );
  check_work(
    &bottom,
    Rect::new(Point::new(5, 10), Size::new(5, 10)),
    Point::new(0, 0),
    DEFAULT_FINAL_PASS,
  );
  assert_eq!(
    samples_remaining,
    top.count_remaining_samples(PassMask::DEFAULT)
      + bottom.count_remaining_samples(PassMask::DEFAULT)
  );
}

#[test]
fn split_vertical_final_pass_top_row_complete() {
  let image = Arc::new(SafeImage::new(Size::new(20, 10)));
  let work = ScanlineWork::new(image.as_view(), Point::new(1, 1), DEFAULT_FINAL_PASS);
  let samples_remaining = work.count_remaining_samples(PassMask::DEFAULT);

  let (left, right) = work.split(PassMask::DEFAULT);
  let right = right.unwrap();

  check_work(
    &left,
    Rect::new(Point::new(0, 1), Size::new(10, 9)),
    Point::new(1, 0),
    DEFAULT_FINAL_PASS,
  );
  check_work(
    &right,
    Rect::new(Point::new(10, 1), Size::new(10, 9)),
    Point::new(0, 0),
    DEFAULT_FINAL_PASS,
  );
  assert_eq!(
    samples_remaining,
    left.count_remaining_samples(PassMask::DEFAULT)
      + right.count_remaining_samples(PassMask::DEFAULT)
  );
}

#[test]
fn split_horizontal_final_pass_two_pixels_remaining() {
  let image = Arc::new(SafeImage::new(Size::new(10, 10)));
  let work = ScanlineWork::new(image.as_view(), Point::new(8, 9), DEFAULT_FINAL_PASS);
  let samples_remaining = work.count_remaining_samples(PassMask::DEFAULT);

  let (left, right) = work.split(PassMask::DEFAULT);
  let right = right.unwrap();

  check_work(
    &left,
    Rect::new(Point::new(8, 9), Size::new(1, 1)),
    Point::new(0, 0),
    DEFAULT_FINAL_PASS,
  );
  check_work(
    &right,
    Rect::new(Point::new(9, 9), Size::new(1, 1)),
    Point::new(0, 0),
    DEFAULT_FINAL_PASS,
  );
  assert_eq!(
    samples_remaining,
    left.count_remaining_samples(PassMask::DEFAULT)
      + right.count_remaining_samples(PassMask::DEFAULT)
  );
}

#[test]
fn split_coarse_final_pass_and_sparse_pass_mask() {
  // Coarse passes align trims and splits to `DIRTY_TILE_SIZE` (64 px) so workers never share a
  // dirty tile while subsampling.
  let coarse_only = pass_mask(4, 1);
  let p4 = coarse_only.first_pass();
  let image = Arc::new(SafeImage::new(Size::new(192, 64)));
  let work = ScanlineWork::new(image.as_view(), Point::new(68, 60), p4);
  let samples_remaining = work.count_remaining_samples(coarse_only);

  let (left, right) = work.split(coarse_only);
  let right = right.unwrap();
  check_work(&left, Rect::new(Point::new(64, 0), Size::new(64, 64)), Point::new(4, 60), p4);
  check_work(&right, Rect::new(Point::new(128, 0), Size::new(64, 64)), Point::new(0, 60), p4);
  assert_eq!(
    samples_remaining,
    left.count_remaining_samples(coarse_only) + right.count_remaining_samples(coarse_only)
  );

  // Coarse final pass trims completed 64-row bands vertically and avoids trimming x before the
  // last coarse row of a single tile strip.
  let tall = Arc::new(SafeImage::new(Size::new(128, 128)));
  let (trimmed_left, trimmed_right) =
    ScanlineWork::new(tall.as_view(), Point::new(8, 68), p4).split(coarse_only);
  let trimmed_right = trimmed_right.unwrap();
  check_work(&trimmed_left, Rect::new(Point::new(0, 64), Size::new(64, 64)), Point::new(8, 4), p4);
  check_work(
    &trimmed_right,
    Rect::new(Point::new(64, 64), Size::new(64, 64)),
    Point::new(0, 4),
    p4,
  );

  let early_row = ScanlineWork::new(image.as_view(), Point::new(68, 0), p4);
  let (early_left, early_right) = early_row.split(coarse_only);
  let early_right = early_right.unwrap();
  check_work(&early_left, Rect::new(Point::new(0, 0), Size::new(128, 64)), Point::new(68, 0), p4);
  check_work(&early_right, Rect::new(Point::new(128, 0), Size::new(64, 64)), Point::new(0, 0), p4);

  // Regions fitting inside a single 64x64 tile stay indivisible during coarse passes.
  let small_coarse = Arc::new(SafeImage::new(Size::new(64, 64)));
  let (kept, none) =
    ScanlineWork::new(small_coarse.as_view(), Point::new(12, 0), p4).split(coarse_only);
  check_work(&kept, Rect::new(Point::new(0, 0), Size::new(64, 64)), Point::new(12, 0), p4);
  assert!(none.is_none());

  let pass_4096x = pass_mask(1, 64);
  let sparse = union_masks(pass_mask(1, 1), pass_4096x);
  let sparse_image = Arc::new(SafeImage::new(Size::new(10, 20)));
  let (top, bottom) =
    ScanlineWork::new(sparse_image.as_view(), Point::new(0, 10), PASS_1X_INDEX).split(sparse);
  let bottom = bottom.unwrap();
  check_work(
    &top,
    Rect::new(Point::new(0, 0), Size::new(10, 10)),
    Point::new(0, 0),
    pass_4096x.first_pass(),
  );
  check_work(
    &bottom,
    Rect::new(Point::new(0, 10), Size::new(10, 10)),
    Point::new(0, 0),
    PASS_1X_INDEX,
  );
}

#[test]
fn split_single_pixel() {
  let image = Arc::new(SafeImage::new(Size::new(1, 1)));
  let work = ScanlineWork::new(image.as_view(), Point::new(0, 0), 0);
  let samples_remaining = work.count_remaining_samples(PassMask::DEFAULT);

  let (left, right) = work.split(PassMask::DEFAULT);

  check_work(&left, Rect::new(Point::new(0, 0), Size::new(1, 1)), Point::new(0, 0), 0);
  assert!(right.is_none());
  assert_eq!(samples_remaining, left.count_remaining_samples(PassMask::DEFAULT));
}

#[test]
fn split_samples_remaining_conserved() {
  let image = Arc::new(SafeImage::new(Size::new(100, 100)));
  let work = ScanlineWork::new(image.as_view(), Point::new(0, 0), 0);
  let initial_samples = work.count_remaining_samples(PassMask::DEFAULT);

  let (left, right) = work.split(PassMask::DEFAULT);
  let right = right.unwrap();

  // The number of samples can increase slightly after a split due to division rounding.
  assert!(
    left.count_remaining_samples(PassMask::DEFAULT)
      + right.count_remaining_samples(PassMask::DEFAULT)
      >= initial_samples
  );
}
