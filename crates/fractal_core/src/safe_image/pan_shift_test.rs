use std::sync::Arc;

#[cfg(not(miri))]
use proptest::prelude::*;

use super::*;

fn fill_distinct_pixels(image: &Arc<SafeImage>, step: u8) {
  let size = image.size();
  let view = image.as_view();
  let batch = view.dirty_batch(step);
  let step_u32 = u32::from(step);
  for y in (0..size.height).step_by(usize::from(step)) {
    for x in (0..size.width).step_by(usize::from(step)) {
      let r = ((x * 7 + y * 13) & 0xff) as u8;
      let g = ((x * 3 + y * 17 + 5) & 0xff) as u8;
      let b = ((x * 11 + y * 5 + 9) & 0xff) as u8;
      let rect = Rect::new(
        Point::new(x, y),
        Size::new(step_u32.min(size.width - x), step_u32.min(size.height - y)),
      );
      view.fill_rect(rect, Rgb::new(r, g, b), &batch);
    }
  }
}

fn reference_zeroed_shift_pixels(source: &[u32], size: Size<u32>, dx: i32, dy: i32) -> Vec<u32> {
  let width = size.width as usize;
  let width_i64 = i64::from(size.width);
  let height_i64 = i64::from(size.height);
  let mut expected = Vec::with_capacity(width * (size.height as usize));
  for row in 0..size.height {
    let source_row_i64 = i64::from(row) - i64::from(dy);
    for column in 0..size.width {
      let source_column_i64 = i64::from(column) - i64::from(dx);
      let pixel = if source_row_i64 >= 0
        && source_row_i64 < height_i64
        && source_column_i64 >= 0
        && source_column_i64 < width_i64
      {
        let source_row = usize::try_from(source_row_i64).unwrap();
        let source_column = usize::try_from(source_column_i64).unwrap();
        source[source_row * width + source_column]
      } else {
        0
      };
      expected.push(pixel);
    }
  }
  expected
}

fn shifted_full_overlap(size: Size<u32>, dx: i32, dy: i32) -> Rect<u32> {
  let x0 = dx.max(0).cast_unsigned();
  let y0 = dy.max(0).cast_unsigned();
  let w = size.width - dx.unsigned_abs();
  let h = size.height - dy.unsigned_abs();
  Rect::new(Point::new(x0, y0), Size::new(w, h))
}

#[test]
fn shift_in_place_clears_stale_dirty_bits_zeroes_margins_and_protects_straddling_steps() {
  // Keep dimensions compact so Miri exercises multi-tile boundaries without 100k+ atomic loops.
  let size = Size::new(72, 68);
  let mut image = Arc::new(SafeImage::new(size));
  fill_distinct_pixels(&image, 4);
  // Leave a pending dirty tile from a cancelled refinement pass; pan-shift must clear dirty bits
  // inside valid_bounds rather than transmitting cancelled refinement pixels.
  image.drain_dirty_tiles(|_| {});
  {
    let view = image.as_view();
    let batch = view.dirty_batch(1);
    view.set_pixel(Point::new(63, 63), Rgb::new(250, 10, 20), &batch);
  }

  let before: Vec<u32> = image.pixels().collect();
  let dx = 6;
  let dy = 2;
  let valid = shifted_full_overlap(size, dx, dy);
  let shifted_copy = SafeImage::new_shifted_from(&image, dx, dy, valid);
  Arc::get_mut(&mut image).unwrap().shift_in_place(dx, dy, valid);

  let expected = reference_zeroed_shift_pixels(&before, size, dx, dy);
  assert_eq!(image.pixels().collect::<Vec<_>>(), expected);
  assert_eq!(shifted_copy.pixels().collect::<Vec<_>>(), expected);

  // Stale dirty bits from cancelled refinement passes are cleared; straddling tiles lock step == 1.
  let mut drained = Vec::new();
  image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(drained, []);
  let mut drained_copy = Vec::new();
  shifted_copy.drain_dirty_tiles(|tile| drained_copy.push(tile));
  assert_eq!(drained_copy, []);
  assert_eq!(image.tile_steps[0].load(Ordering::Acquire), 1);

  // Shifting by an exact multiple of 64 leaves completely exposed tile columns unwritten so coarse
  // workers can still emit strided step > 1 tiles on them, while shifting every row's pixels.
  let aligned_size = Size::new(128, 8);
  let mut aligned_image = Arc::new(SafeImage::new(aligned_size));
  fill_distinct_pixels(&aligned_image, 8);
  aligned_image.drain_dirty_tiles(|_| {});
  let aligned_before: Vec<u32> = aligned_image.pixels().collect();
  let aligned_valid = shifted_full_overlap(aligned_size, 64, 0);
  Arc::get_mut(&mut aligned_image).unwrap().shift_in_place(64, 0, aligned_valid);
  assert_eq!(
    aligned_image.pixels().collect::<Vec<_>>(),
    reference_zeroed_shift_pixels(&aligned_before, aligned_size, 64, 0)
  );
  assert_eq!(aligned_image.tile_steps[0].load(Ordering::Acquire), UNWRITTEN_TILE_STEP);
  assert_eq!(aligned_image.tile_steps[1].load(Ordering::Acquire), 8);

  // Also cover negative `(dx, dy)` and pure vertical (`dx == 0`) shifts under Miri on compact
  // multi-row buffers.
  for (dx_case, dy_case) in [(-3, -2), (0, 3), (0, -3)] {
    let small_size = Size::new(12, 8);
    let mut small_image = Arc::new(SafeImage::new(small_size));
    fill_distinct_pixels(&small_image, 2);
    let small_before: Vec<u32> = small_image.pixels().collect();
    let small_valid = shifted_full_overlap(small_size, dx_case, dy_case);
    let small_copy = SafeImage::new_shifted_from(&small_image, dx_case, dy_case, small_valid);
    Arc::get_mut(&mut small_image).unwrap().shift_in_place(dx_case, dy_case, small_valid);
    let small_expected = reference_zeroed_shift_pixels(&small_before, small_size, dx_case, dy_case);
    assert_eq!(small_image.pixels().collect::<Vec<_>>(), small_expected);
    assert_eq!(small_copy.pixels().collect::<Vec<_>>(), small_expected);
  }
}

#[test]
#[should_panic(expected = "pan shift requires a non-zero offset")]
fn shift_in_place_rejects_zero_offset() {
  let size = Size::new(8, 8);
  let mut image = Arc::new(SafeImage::new(size));
  Arc::get_mut(&mut image).unwrap().shift_in_place(0, 0, Rect::new(Point::new(0, 0), size));
}

#[test]
#[should_panic(expected = "shifted valid bounds must lie within the shifted overlap region")]
fn shift_in_place_rejects_valid_bounds_past_negative_horizontal_overlap() {
  let size = Size::new(16, 16);
  let mut image = Arc::new(SafeImage::new(size));
  Arc::get_mut(&mut image).unwrap().shift_in_place(
    -4,
    0,
    Rect::new(Point::new(0, 0), Size::new(13, 16)),
  );
}

#[test]
#[should_panic(expected = "shifted valid bounds must lie within the shifted overlap region")]
fn shift_in_place_rejects_valid_bounds_past_negative_vertical_overlap() {
  let size = Size::new(16, 16);
  let mut image = Arc::new(SafeImage::new(size));
  Arc::get_mut(&mut image).unwrap().shift_in_place(
    0,
    -4,
    Rect::new(Point::new(0, 0), Size::new(16, 13)),
  );
}

#[cfg(not(miri))]
#[test]
fn shift_tile_steps_handles_heterogeneous_multi_tile_grid_clipping_and_axis_alignment() {
  let size = Size::new(192, 192);
  let make_grid = || {
    let image = Arc::new(SafeImage::new(size));
    let steps_grid = [[32_u8, 16, 8], [16, 4, 2], [8, 2, 1]];
    let view = image.as_view();
    for (tile_y, row_steps) in steps_grid.iter().enumerate() {
      for (tile_x, &step) in row_steps.iter().enumerate() {
        let batch = view.dirty_batch(step);
        view.set_pixel(
          Point::new(u32::try_from(tile_x * 64).unwrap(), u32::try_from(tile_y * 64).unwrap()),
          Rgb::new(1, 2, 3),
          &batch,
        );
      }
    }
    image.drain_dirty_tiles(|_| {});
    image
  };

  // Clipped valid_bounds leaves only center tile (1, 1) fully valid; dx=8, dy=4 aligns to
  // min_step=4.
  let mut clipped = make_grid();
  let clipped_valid = Rect::new(Point::new(8, 4), Size::new(176, 176));
  Arc::get_mut(&mut clipped).unwrap().shift_in_place(8, 4, clipped_valid);
  let steps: Vec<u8> = clipped.tile_steps.iter().map(|s| s.load(Ordering::Acquire)).collect();
  assert_eq!(steps, vec![1, 1, 1, 1, 4, 1, 1, 1, 1]);

  // Exact tile-multiple shift (+64, +64) preserves exact single-tile source step without bleeding
  // into adjacent lower-step tiles.
  let mut aligned = make_grid();
  let aligned_valid = shifted_full_overlap(size, 64, 64);
  Arc::get_mut(&mut aligned).unwrap().shift_in_place(64, 64, aligned_valid);
  let aligned_steps: Vec<u8> =
    aligned.tile_steps.iter().map(|s| s.load(Ordering::Acquire)).collect();
  assert_eq!(
    aligned_steps,
    vec![
      UNWRITTEN_TILE_STEP,
      UNWRITTEN_TILE_STEP,
      UNWRITTEN_TILE_STEP,
      UNWRITTEN_TILE_STEP,
      32,
      16,
      UNWRITTEN_TILE_STEP,
      16,
      4,
    ]
  );

  // Either axis misaligned to min_step=4 forces tile (1, 1) down to step == 1.
  for (dx_misaligned, dy_misaligned) in [(8, 2), (2, 8)] {
    let mut misaligned = make_grid();
    let full_valid = shifted_full_overlap(size, dx_misaligned, dy_misaligned);
    Arc::get_mut(&mut misaligned).unwrap().shift_in_place(dx_misaligned, dy_misaligned, full_valid);
    assert_eq!(misaligned.tile_steps[4].load(Ordering::Acquire), 1);
  }
}

#[cfg(not(miri))]
proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_shift_in_place_and_new_shifted_from_match_zeroed_margin_reference(
    width in 2_u32..=140,
    height in 2_u32..=140,
    dx_raw in -139_i32..=139,
    dy_raw in -139_i32..=139,
    step_pow in 0_u32..=4,
  ) {
    let max_dx = i32::try_from(width - 1).unwrap();
    let max_dy = i32::try_from(height - 1).unwrap();
    let dx = dx_raw.clamp(-max_dx, max_dx);
    let dy = dy_raw.clamp(-max_dy, max_dy);
    prop_assume!(dx != 0 || dy != 0);

    let size = Size::new(width, height);
    let step = 1_u8 << step_pow;
    let mut image = Arc::new(SafeImage::new(size));
    fill_distinct_pixels(&image, step);

    let before: Vec<u32> = image.pixels().collect();
    let valid = shifted_full_overlap(size, dx, dy);
    let copied = SafeImage::new_shifted_from(&image, dx, dy, valid);
    Arc::get_mut(&mut image).unwrap().shift_in_place(dx, dy, valid);

    let expected = reference_zeroed_shift_pixels(&before, size, dx, dy);
    prop_assert_eq!(image.pixels().collect::<Vec<_>>(), expected.as_slice());
    prop_assert_eq!(copied.pixels().collect::<Vec<_>>(), expected.as_slice());
  }
}
