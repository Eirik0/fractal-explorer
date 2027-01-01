use std::cmp::Ordering as CmpOrdering;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};

use crate::geometry::{Point, Rect, Size};

pub(super) struct ShiftParams {
  pub(super) size: Size<u32>,
  pub(super) tiles_x: u32,
  pub(super) tile_size: u32,
  pub(super) unwritten_step: u8,
  pub(super) dx: i32,
  pub(super) dy: i32,
  pub(super) valid_bounds: Rect<u32>,
}

pub(super) struct ShiftedImageData {
  pub(super) buffer: Box<[AtomicU32]>,
  pub(super) dirty_tiles: Box<[AtomicU64]>,
  pub(super) tile_steps: Box<[AtomicU8]>,
}

/// Shifts pixels and per-tile step metadata in place by `(dx, dy)` backing pixels, zeroing newly
/// exposed margins (`alpha = 0`) and clearing dirty-tile bits so cancelled refinement passes never
/// pollute subsequent pan-strip frames.
pub(super) fn shift_in_place(
  params: &ShiftParams,
  buffer: &mut [AtomicU32],
  dirty_tiles: &mut [AtomicU64],
  tile_steps: &mut [AtomicU8],
) {
  assert_shift_preconditions(params);

  let width = params.size.width as usize;
  let height = params.size.height as usize;
  let abs_dy = params.dy.unsigned_abs() as usize;

  match params.dy.cmp(&0) {
    CmpOrdering::Greater => {
      for row in (abs_dy..height).rev() {
        shift_row_in_place(buffer, row * width, (row - abs_dy) * width, width, params.dx);
      }
      zero_slice(&mut buffer[..abs_dy * width]);
    }
    CmpOrdering::Less => {
      let copied_rows = height - abs_dy;
      for row in 0..copied_rows {
        shift_row_in_place(buffer, row * width, (row + abs_dy) * width, width, params.dx);
      }
      zero_slice(&mut buffer[copied_rows * width..]);
    }
    CmpOrdering::Equal => {
      for row in 0..height {
        shift_row_in_place(buffer, row * width, row * width, width, params.dx);
      }
    }
  }

  let old_steps: Vec<u8> = tile_steps.iter_mut().map(|step| *step.get_mut()).collect();
  let new_steps = shift_tile_steps(params, &old_steps);

  for slot in dirty_tiles {
    *slot.get_mut() = 0;
  }
  for (slot, step) in tile_steps.iter_mut().zip(new_steps) {
    *slot.get_mut() = step;
  }
}

/// Allocates shifted pixel and tile metadata buffers from an immutable source (used when an async
/// reader holds a live `Arc<SafeImage>` clone during `encode_frame`), copying shifted pixels with
/// zeroed (`alpha = 0`) exposed margins and cleared dirty bits.
pub(super) fn build_shifted_copy(
  params: &ShiftParams,
  source_buffer: &[AtomicU32],
  dirty_word_count: usize,
  source_steps: &[AtomicU8],
) -> ShiftedImageData {
  assert_shift_preconditions(params);

  let width = params.size.width as usize;
  let height = params.size.height as usize;
  let height_i64 = i64::from(params.size.height);
  let shift_rows = i64::from(params.dy);
  let leading_zeros = usize::try_from(params.dx.max(0)).expect("non-negative dx fits in usize");
  let trailing_zeros =
    usize::try_from((-params.dx).max(0)).expect("non-negative -dx fits in usize");
  let source_column_start = trailing_zeros;
  let source_column_end = width - leading_zeros;

  let mut buffer = Vec::with_capacity(width * height);
  for row in 0..params.size.height {
    let source_row_i64 = i64::from(row) - shift_rows;
    if source_row_i64 < 0 || source_row_i64 >= height_i64 {
      buffer.resize_with(buffer.len() + width, || AtomicU32::new(0));
      continue;
    }
    let source_row = usize::try_from(source_row_i64).expect("in-bounds row fits in usize") * width;
    buffer.resize_with(buffer.len() + leading_zeros, || AtomicU32::new(0));
    let row_slice =
      &source_buffer[source_row + source_column_start..source_row + source_column_end];
    buffer.extend(row_slice.iter().map(|pixel| AtomicU32::new(pixel.load(Ordering::Relaxed))));
    buffer.resize_with(buffer.len() + trailing_zeros, || AtomicU32::new(0));
  }

  let old_steps: Vec<u8> = source_steps.iter().map(|step| step.load(Ordering::Acquire)).collect();
  let new_steps = shift_tile_steps(params, &old_steps);

  ShiftedImageData {
    buffer: buffer.into_boxed_slice(),
    dirty_tiles: (0..dirty_word_count)
      .map(|_| AtomicU64::new(0))
      .collect::<Vec<_>>()
      .into_boxed_slice(),
    tile_steps: new_steps.into_iter().map(AtomicU8::new).collect::<Vec<_>>().into_boxed_slice(),
  }
}

fn assert_shift_preconditions(params: &ShiftParams) {
  let ShiftParams { size, dx, dy, valid_bounds, .. } = *params;
  assert!(dx != 0 || dy != 0, "pan shift requires a non-zero offset");
  assert!(dx.unsigned_abs() < size.width, "horizontal pan shift must leave overlapping pixels");
  assert!(dy.unsigned_abs() < size.height, "vertical pan shift must leave overlapping pixels");
  assert!(valid_bounds.size.width > 0, "shifted valid bounds width must be non-zero");
  assert!(valid_bounds.size.height > 0, "shifted valid bounds height must be non-zero");
  assert!(
    valid_bounds.origin.x.saturating_add(valid_bounds.size.width) <= size.width
      && valid_bounds.origin.y.saturating_add(valid_bounds.size.height) <= size.height,
    "shifted valid bounds must lie within image dimensions"
  );
  // Every pixel in `valid_bounds` must originate from an in-bounds source pixel after `(dx, dy)`.
  let min_x = dx.max(0).cast_unsigned();
  let min_y = dy.max(0).cast_unsigned();
  let max_x = size.width - (-dx).max(0).cast_unsigned();
  let max_y = size.height - (-dy).max(0).cast_unsigned();
  assert!(
    valid_bounds.origin.x >= min_x
      && valid_bounds.origin.y >= min_y
      && valid_bounds.origin.x + valid_bounds.size.width <= max_x
      && valid_bounds.origin.y + valid_bounds.size.height <= max_y,
    "shifted valid bounds must lie within the shifted overlap region"
  );
}

fn shift_row_in_place(
  buffer: &mut [AtomicU32],
  destination_start: usize,
  source_start: usize,
  width: usize,
  dx: i32,
) {
  let abs_dx = dx.unsigned_abs() as usize;
  match dx.cmp(&0) {
    CmpOrdering::Greater => {
      for x in (abs_dx..width).rev() {
        let pixel = *buffer[source_start + (x - abs_dx)].get_mut();
        *buffer[destination_start + x].get_mut() = pixel;
      }
      zero_slice(&mut buffer[destination_start..destination_start + abs_dx]);
    }
    CmpOrdering::Less => {
      let copied = width - abs_dx;
      for x in 0..copied {
        let pixel = *buffer[source_start + (x + abs_dx)].get_mut();
        *buffer[destination_start + x].get_mut() = pixel;
      }
      zero_slice(&mut buffer[destination_start + copied..destination_start + width]);
    }
    CmpOrdering::Equal => {
      copy_row_in_place(buffer, destination_start, source_start, width);
    }
  }
}

fn copy_row_in_place(
  buffer: &mut [AtomicU32],
  destination_start: usize,
  source_start: usize,
  width: usize,
) {
  for x in 0..width {
    let pixel = *buffer[source_start + x].get_mut();
    *buffer[destination_start + x].get_mut() = pixel;
  }
}

fn zero_slice(pixels: &mut [AtomicU32]) {
  for pixel in pixels {
    *pixel.get_mut() = 0;
  }
}

fn shift_tile_steps(params: &ShiftParams, old_steps: &[u8]) -> Vec<u8> {
  let ShiftParams { size, tiles_x, tile_size, unwritten_step, dx, dy, valid_bounds } = *params;
  let tiles_y = size.height.div_ceil(tile_size);
  let mut new_steps = vec![unwritten_step; old_steps.len()];

  let valid_right = valid_bounds.origin.x + valid_bounds.size.width;
  let valid_bottom = valid_bounds.origin.y + valid_bounds.size.height;

  for tile_y in 0..tiles_y {
    let tile_top = tile_y * tile_size;
    let tile_bottom = (tile_top + tile_size).min(size.height);
    for tile_x in 0..tiles_x {
      let tile_left = tile_x * tile_size;
      let tile_right = (tile_left + tile_size).min(size.width);

      let overlap_left = tile_left.max(valid_bounds.origin.x);
      let overlap_top = tile_top.max(valid_bounds.origin.y);
      let overlap_right = tile_right.min(valid_right);
      let overlap_bottom = tile_bottom.min(valid_bottom);
      if overlap_left >= overlap_right || overlap_top >= overlap_bottom {
        continue;
      }

      let destination_index = (tile_y as usize) * (tiles_x as usize) + (tile_x as usize);
      let fully_valid = overlap_left == tile_left
        && overlap_top == tile_top
        && overlap_right == tile_right
        && overlap_bottom == tile_bottom;

      let source_left = offset_coordinate_back(overlap_left, dx);
      let source_top = offset_coordinate_back(overlap_top, dy);
      let source_right = offset_coordinate_back(overlap_right, dx);
      let source_bottom = offset_coordinate_back(overlap_bottom, dy);

      let source_rect = Rect::new(
        Point::new(source_left, source_top),
        Size::new(source_right - source_left, source_bottom - source_top),
      );
      let min_step = inspect_source_step(source_rect, params, old_steps);
      let max_step = u8::try_from(tile_size).expect("tile size fits in u8");
      assert!(
        min_step >= 1 && min_step <= max_step && min_step.is_power_of_two(),
        "preserved valid tile must originate from written source tiles"
      );

      let step_aligned =
        dx.rem_euclid(i32::from(min_step)) == 0 && dy.rem_euclid(i32::from(min_step)) == 0;
      new_steps[destination_index] = if fully_valid && step_aligned { min_step } else { 1 };
    }
  }

  new_steps
}

fn inspect_source_step(source_rect: Rect<u32>, params: &ShiftParams, old_steps: &[u8]) -> u8 {
  let column_start = source_rect.origin.x / params.tile_size;
  let column_end = (source_rect.origin.x + source_rect.size.width - 1) / params.tile_size;
  let row_start = source_rect.origin.y / params.tile_size;
  let row_end = (source_rect.origin.y + source_rect.size.height - 1) / params.tile_size;

  let mut min_step = params.unwritten_step;
  for row in row_start..=row_end {
    let row_base = (row as usize) * (params.tiles_x as usize);
    for column in column_start..=column_end {
      let index = row_base + (column as usize);
      min_step = min_step.min(old_steps[index]);
    }
  }
  min_step
}

fn offset_coordinate_back(destination_coordinate: u32, delta: i32) -> u32 {
  let shifted = i64::from(destination_coordinate) - i64::from(delta);
  u32::try_from(shifted).expect("shifted overlap source coordinate fits in u32")
}
