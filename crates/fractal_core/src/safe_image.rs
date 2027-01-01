mod dirty_merger;
mod pan_shift;

use std::cell::Cell;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};

use self::dirty_merger::DirtyRectMerger;
use crate::geometry::{Point, Rect, Size};
use crate::palette::Rgb;

pub const DIRTY_TILE_SIZE: u32 = 64;
const DIRTY_TILE_SHIFT: u32 = 6;
const UNWRITTEN_TILE_STEP: u8 = u8::MAX;
const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  const fn assert_send<T: Send>() {}
  assert!(usize::BITS >= u32::BITS);
  assert!((1_u32 << DIRTY_TILE_SHIFT) == DIRTY_TILE_SIZE);
  assert_send_sync::<DirtyTile>();
  assert_send_sync::<SafeImage>();
  assert_send_sync::<SafeImageView>();
  assert_send::<DirtyTileBatch<'_>>();
};

/// A merged dirty pixel rectangle paired with the finest power-of-two subsample step (`1..=64`)
/// written across its constituent `64x64` tiles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirtyTile {
  pub rect: Rect<u32>,
  pub step: u8,
}

impl DirtyTile {
  #[must_use]
  pub const fn new(rect: Rect<u32>, step: u8) -> Self {
    assert!(is_valid_tile_step(step), "dirty tile step must be a power of two in 1..=64");
    Self { rect, step }
  }
}

/// A lock-free image buffer backed by `AtomicU32` pixels, a `64x64`-tile atomic dirty bitmask
/// (`<= 1 KiB` up to 8K), and per-tile `AtomicU8` subsample step metadata (`~2 KiB` at 4K).
///
/// `proof-ref: concurrency_01#lock-free-tile-release-acquire-ordering`
#[derive(Debug)]
pub struct SafeImage {
  size: Size<u32>,
  tiles_x: u32,
  buffer: Box<[AtomicU32]>,
  dirty_tiles: Box<[AtomicU64]>,
  tile_steps: Box<[AtomicU8]>,
}

impl SafeImage {
  #[must_use]
  pub fn new(size: Size<u32>) -> Self {
    assert!(size.width > 0, "image dimensions must be non-zero (width == 0)");
    assert!(size.height > 0, "image dimensions must be non-zero (height == 0)");
    let buffer_size = usize::try_from(size.area()).expect("image area fits in usize");
    let buffer = (0..buffer_size).map(|_| AtomicU32::new(0)).collect::<Vec<_>>().into_boxed_slice();
    let tiles_x = size.width.div_ceil(DIRTY_TILE_SIZE);
    let tiles_y = size.height.div_ceil(DIRTY_TILE_SIZE);
    let tile_count =
      usize::try_from(u64::from(tiles_x) * u64::from(tiles_y)).expect("tile count fits in usize");
    let dirty_words = tile_count.div_ceil(u64::BITS as usize);
    let dirty_tiles =
      (0..dirty_words).map(|_| AtomicU64::new(0)).collect::<Vec<_>>().into_boxed_slice();
    let tile_steps = (0..tile_count)
      .map(|_| AtomicU8::new(UNWRITTEN_TILE_STEP))
      .collect::<Vec<_>>()
      .into_boxed_slice();
    Self { size, tiles_x, buffer, dirty_tiles, tile_steps }
  }

  /// Allocates a fresh shifted `SafeImage` from an immutable `source` when an asynchronous reader
  /// holds a live `Arc<SafeImage>` clone, preserving shifted pixels inside `valid_bounds`, zeroing
  /// newly exposed margins, clearing dirty bits, and updating tile step metadata.
  #[must_use]
  pub fn new_shifted_from(source: &Self, dx: i32, dy: i32, valid_bounds: Rect<u32>) -> Self {
    let params = pan_shift::ShiftParams {
      size: source.size,
      tiles_x: source.tiles_x,
      tile_size: DIRTY_TILE_SIZE,
      unwritten_step: UNWRITTEN_TILE_STEP,
      dx,
      dy,
      valid_bounds,
    };
    let shifted = pan_shift::build_shifted_copy(
      &params,
      &source.buffer,
      source.dirty_tiles.len(),
      &source.tile_steps,
    );
    Self {
      size: source.size,
      tiles_x: source.tiles_x,
      buffer: shifted.buffer,
      dirty_tiles: shifted.dirty_tiles,
      tile_steps: shifted.tile_steps,
    }
  }

  pub fn pixels(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
    self.buffer.iter().map(|pixel| pixel.load(Ordering::Relaxed))
  }

  /// Exposes the contiguous row-major `AtomicU32` pixel backing slice (`[r, g, b, 255]` LE words)
  /// for lock-free shared-memory readers.
  #[must_use]
  pub const fn as_atomic_slice(&self) -> &[AtomicU32] {
    &self.buffer
  }

  #[must_use]
  pub const fn size(&self) -> Size<u32> {
    self.size
  }

  /// Zeroes all pixels (`alpha = 0`), dirty-tile bits, and per-tile subsample steps when the caller
  /// holds exclusive ownership (`Arc::get_mut`), eliminating stale-pose pixels before a render that
  /// does not start with a full-tile `step == 64` pass.
  pub fn clear(&mut self) {
    for pixel in &mut self.buffer {
      *pixel.get_mut() = 0;
    }
    self.reset_tile_metadata();
  }

  /// Resets dirty-tile bits and per-tile subsample steps without wiping pixel memory when exclusive
  /// ownership is held and the upcoming render starts with a full-tile `1/4096` (`step == 64`)
  /// pass that overwrites every pixel of each tile before publishing it.
  pub fn reset_tile_metadata(&mut self) {
    for word in &mut self.dirty_tiles {
      *word.get_mut() = 0;
    }
    for step in &mut self.tile_steps {
      *step.get_mut() = UNWRITTEN_TILE_STEP;
    }
  }

  /// Shifts pixels and per-tile step metadata in place by `(dx, dy)` backing pixels when exclusive
  /// ownership (`Arc::get_mut`) is held, zeroing newly exposed margins and clearing dirty-tile
  /// bits so cancelled refinement passes never pollute pan-strip frames.
  ///
  /// `proof-ref: concurrency_01#lossless-pan-shift-published-clamping-and-disjoint-strips`
  pub fn shift_in_place(&mut self, dx: i32, dy: i32, valid_bounds: Rect<u32>) {
    let params = pan_shift::ShiftParams {
      size: self.size,
      tiles_x: self.tiles_x,
      tile_size: DIRTY_TILE_SIZE,
      unwritten_step: UNWRITTEN_TILE_STEP,
      dx,
      dy,
      valid_bounds,
    };
    pan_shift::shift_in_place(
      &params,
      &mut self.buffer,
      &mut self.dirty_tiles,
      &mut self.tile_steps,
    );
  }

  /// Marks every `64x64` tile already written during the current render dirty (e.g., to trigger a
  /// refresh for a newly connected client without publishing unwritten zero-clear tiles).
  pub fn mark_written_dirty(&self) {
    // Use atomic RMW `fetch_or` rather than `store` so concurrent worker release sequences are
    // preserved.
    for (word_index, step_chunk) in self.tile_steps.chunks(u64::BITS as usize).enumerate() {
      let mut mask = 0_u64;
      for (bit, slot) in step_chunk.iter().enumerate() {
        if slot.load(Ordering::Acquire) != UNWRITTEN_TILE_STEP {
          mask |= 1_u64 << bit;
        }
      }
      if mask != 0 {
        self.dirty_tiles[word_index].fetch_or(mask, Ordering::Release);
      }
    }
  }

  /// Atomically drains every dirty `64x64` tile (`Ordering::Acquire`), merges contiguous same-step
  /// horizontal runs and matching vertical spans into maximal disjoint pixel rectangles, and
  /// invokes `visit` with each clipped [`DirtyTile`].
  pub fn drain_dirty_tiles(&self, mut visit: impl FnMut(DirtyTile)) {
    let tiles_x = self.tiles_x;
    let mut emit = |rect, step| visit(DirtyTile::new(rect, step));
    let mut merger = DirtyRectMerger::new(self.size, DIRTY_TILE_SIZE);
    for (word_index, word) in self.dirty_tiles.iter().enumerate() {
      if word.load(Ordering::Relaxed) == 0 {
        continue;
      }
      let mut bits = word.swap(0, Ordering::Acquire);
      let base = word_index * (u64::BITS as usize);
      while bits != 0 {
        let bit = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        #[expect(
          clippy::cast_possible_truncation,
          reason = "tile index fits in u32 for valid image dimensions"
        )]
        let tile_index = (base + bit) as u32;
        let step = self.tile_steps[tile_index as usize].load(Ordering::Acquire);
        assert!(
          is_valid_tile_step(step),
          "dirty tile must record a valid subsample step before setting its dirty bit"
        );
        merger.push_tile(tile_index % tiles_x, tile_index / tiles_x, step, &mut emit);
      }
    }
    merger.finish(&mut emit);
  }

  /// Appends subsampled row-major RGBA pixels inside `rect` stepped by a power-of-two `step`
  /// (`1..=64`) directly onto `destination` as little-endian bytes (`Ordering::Relaxed`).
  pub fn append_rect_strided_le_bytes(&self, rect: Rect<u32>, step: u8, destination: &mut Vec<u8>) {
    assert!(is_valid_tile_step(step), "tile step must be a power of two in 1..=64");
    if step == 1 {
      self.append_rect_le_bytes(rect, destination);
      return;
    }
    let _area = self.assert_rect_in_bounds(rect);
    let step_u32 = u32::from(step);
    let step_usize = usize::from(step);
    let grid_w = rect.size.width.div_ceil(step_u32) as usize;
    let grid_h = rect.size.height.div_ceil(step_u32) as usize;
    let pixel_count = grid_w.checked_mul(grid_h).expect("subsampled pixel count fits in usize");
    destination.reserve(pixel_count.checked_mul(4).expect("subsampled byte length fits in usize"));

    let stride = self.size.width as usize;
    let start_x = rect.origin.x as usize;
    let end_x = (rect.origin.x + rect.size.width) as usize;
    let start_y = rect.origin.y as usize;
    let end_y = (rect.origin.y + rect.size.height) as usize;
    for y in (start_y..end_y).step_by(step_usize) {
      let row_offset = y * stride;
      let row_slice = &self.buffer[row_offset + start_x..row_offset + end_x];
      destination.extend(
        row_slice
          .iter()
          .step_by(step_usize)
          .flat_map(|pixel| pixel.load(Ordering::Relaxed).to_le_bytes()),
      );
    }
  }

  #[must_use]
  pub fn as_view(self: &Arc<Self>) -> SafeImageView {
    let bounds = Rect::new(Point::new(0, 0), self.size);
    SafeImageView {
      image: Arc::clone(self),
      start_offset: 0,
      stride: self.size.width as usize,
      bounds,
    }
  }

  fn append_rect_le_bytes(&self, rect: Rect<u32>, destination: &mut Vec<u8>) {
    let area = self.assert_rect_in_bounds(rect);
    destination.reserve(area.checked_mul(4).expect("pixel byte length fits in usize"));

    let width = rect.size.width as usize;
    let height = rect.size.height as usize;
    let stride = self.size.width as usize;
    let mut offset = (rect.origin.y as usize) * stride + (rect.origin.x as usize);

    if width == stride {
      append_slice_le_bytes(&self.buffer[offset..offset + area], destination);
      return;
    }
    for _ in 0..height {
      append_slice_le_bytes(&self.buffer[offset..offset + width], destination);
      offset += stride;
    }
  }

  fn assert_rect_in_bounds(&self, rect: Rect<u32>) -> usize {
    assert!(rect.size.width > 0, "copy rect width must be non-zero");
    assert!(rect.size.height > 0, "copy rect height must be non-zero");
    assert!(
      rect.origin.x.checked_add(rect.size.width).is_some_and(|end_x| end_x <= self.size.width),
      "copy rect exceeds image width"
    );
    assert!(
      rect.origin.y.checked_add(rect.size.height).is_some_and(|end_y| end_y <= self.size.height),
      "copy rect exceeds image height"
    );
    usize::try_from(rect.size.area()).expect("copy rect area fits in usize")
  }

  #[inline]
  const fn dirty_tile_index(&self, tile_column: u32, tile_row: u32) -> usize {
    (tile_row as usize) * (self.tiles_x as usize) + (tile_column as usize)
  }

  #[inline]
  fn record_tile_step(&self, tile_index: usize, step: u8) {
    let slot = &self.tile_steps[tile_index];
    if slot.load(Ordering::Relaxed) > step {
      slot.fetch_min(step, Ordering::Release);
    }
  }
}

/// Zero-allocation per-worker accumulator coalescing `64x64` dirty-tile bits and step metadata.
///
/// Tracks each tile's finest written subsample step (`<= 7` atomic updates per tile over a full
/// render) and flushes any remaining dirty bits on drop so early returns (`Cancel`, `Split`,
/// `Yield`) never drop updates.
#[derive(Debug)]
#[must_use]
pub struct DirtyTileBatch<'a> {
  image: &'a SafeImage,
  pass_step: u8,
  word_index: Cell<usize>,
  mask: Cell<u64>,
}

impl<'a> DirtyTileBatch<'a> {
  #[inline]
  pub fn flush(&self) {
    let current_mask = self.mask.replace(0);
    if current_mask != 0 {
      self.image.dirty_tiles[self.word_index.get()].fetch_or(current_mask, Ordering::Release);
    }
  }

  #[inline]
  const fn new(image: &'a SafeImage, pass_step: u8) -> Self {
    assert!(is_valid_tile_step(pass_step), "dirty tile batch step must be valid");
    Self { image, pass_step, word_index: Cell::new(0), mask: Cell::new(0) }
  }

  #[inline]
  fn record_pixel(&self, global_x: u32, global_y: u32) {
    self.record_tile(global_x >> DIRTY_TILE_SHIFT, global_y >> DIRTY_TILE_SHIFT);
  }

  #[inline]
  fn record_rect(&self, rect: Rect<u32>) {
    let column_start = rect.origin.x >> DIRTY_TILE_SHIFT;
    let column_end = (rect.origin.x + rect.size.width - 1) >> DIRTY_TILE_SHIFT;
    let row_start = rect.origin.y >> DIRTY_TILE_SHIFT;
    let row_end = (rect.origin.y + rect.size.height - 1) >> DIRTY_TILE_SHIFT;
    for row in row_start..=row_end {
      for column in column_start..=column_end {
        self.record_tile(column, row);
      }
    }
  }

  #[inline]
  fn record_tile(&self, tile_column: u32, tile_row: u32) {
    let tile_index = self.image.dirty_tile_index(tile_column, tile_row);
    let word_index = tile_index >> 6;
    let bit = 1_u64 << (tile_index & 63);
    let current_mask = self.mask.get();
    if self.word_index.get() == word_index {
      if (current_mask & bit) == 0 {
        self.image.record_tile_step(tile_index, self.pass_step);
      }
      self.mask.set(current_mask | bit);
      return;
    }
    if current_mask != 0 {
      self.image.dirty_tiles[self.word_index.get()].fetch_or(current_mask, Ordering::Release);
    }
    self.image.record_tile_step(tile_index, self.pass_step);
    self.word_index.set(word_index);
    self.mask.set(bit);
  }
}

impl Drop for DirtyTileBatch<'_> {
  fn drop(&mut self) {
    self.flush();
  }
}

/// A view into a rectangular sub-region of a `SafeImage`.
///
/// Designed to be split into strictly disjoint sub-views so multiple worker threads can write in
/// parallel without locks.
#[derive(Clone, Debug)]
pub struct SafeImageView {
  image: Arc<SafeImage>,
  start_offset: usize,
  stride: usize,
  bounds: Rect<u32>,
}

impl SafeImageView {
  #[must_use]
  pub const fn bounds(&self) -> Rect<u32> {
    self.bounds
  }

  pub fn dirty_batch(&self, pass_step: u8) -> DirtyTileBatch<'_> {
    DirtyTileBatch::new(&self.image, pass_step)
  }

  /// Writes a single pixel and records its `64x64` tile into `batch` without executing a per-pixel
  /// atomic RMW.
  #[inline]
  pub fn set_pixel(&self, point: Point<u32>, color: Rgb, batch: &DirtyTileBatch<'_>) {
    debug_assert!(
      ptr::eq(Arc::as_ptr(&self.image), batch.image),
      "dirty batch must belong to the same SafeImage"
    );
    debug_assert!(
      point.x < self.bounds.size.width && point.y < self.bounds.size.height,
      "pixel out of view bounds"
    );
    let index = self.start_offset + (point.y as usize) * self.stride + (point.x as usize);
    self.image.buffer[index].store(color.to_u32(), Ordering::Relaxed);
    batch.record_pixel(self.bounds.origin.x + point.x, self.bounds.origin.y + point.y);
  }

  /// Fills a clipped rectangular region (in view-local coordinates) and records its `64x64` tiles
  /// into `batch`.
  #[inline]
  pub fn fill_rect(&self, rect: Rect<u32>, color: Rgb, batch: &DirtyTileBatch<'_>) {
    debug_assert!(
      ptr::eq(Arc::as_ptr(&self.image), batch.image),
      "dirty batch must belong to the same SafeImage"
    );
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;

    let clipped_width = width.min(self.bounds.size.width.saturating_sub(x));
    let clipped_height = height.min(self.bounds.size.height.saturating_sub(y));
    if clipped_width == 0 || clipped_height == 0 {
      return;
    }
    let width = clipped_width as usize;
    let height = clipped_height as usize;
    let color_value = color.to_u32();

    let mut offset = self.start_offset + (y as usize) * self.stride + (x as usize);
    for _ in 0..height {
      for pixel in &self.image.buffer[offset..offset + width] {
        pixel.store(color_value, Ordering::Relaxed);
      }
      offset += self.stride;
    }
    batch.record_rect(Rect::new(
      Point::new(self.bounds.origin.x + x, self.bounds.origin.y + y),
      Size::new(clipped_width, clipped_height),
    ));
  }

  #[must_use]
  pub const fn can_split(&self, align: u32) -> bool {
    assert!(align > 0, "split alignment must be non-zero");
    self.bounds.size.width > align || self.bounds.size.height > align
  }

  #[must_use]
  pub fn split_longest_axis(self, align: u32) -> (Self, Self) {
    if self.is_landscape() { self.split_vertically(align) } else { self.split_horizontally(align) }
  }

  #[must_use]
  pub const fn is_landscape(&self) -> bool {
    self.bounds.size.width >= self.bounds.size.height
  }

  #[must_use]
  pub fn split_horizontally(self, align: u32) -> (Self, Self) {
    let Size { width, height } = self.bounds.size;
    let h1 = split_aligned_midpoint(height, align);
    let h2 = height - h1;
    let top = self.clone().into_sub_image(Rect::new(Point::new(0, 0), Size::new(width, h1)));
    let bottom = self.into_sub_image(Rect::new(Point::new(0, h1), Size::new(width, h2)));
    (top, bottom)
  }

  #[must_use]
  pub fn split_vertically(self, align: u32) -> (Self, Self) {
    let Size { width, height } = self.bounds.size;
    let w1 = split_aligned_midpoint(width, align);
    let w2 = width - w1;
    let left = self.clone().into_sub_image(Rect::new(Point::new(0, 0), Size::new(w1, height)));
    let right = self.into_sub_image(Rect::new(Point::new(w1, 0), Size::new(w2, height)));
    (left, right)
  }

  #[must_use]
  pub fn discard_top_rows(self, n: u32) -> Self {
    let Size { width, height } = self.bounds.size;
    assert!(n < height, "cannot discard all rows from view");
    let new_height = height - n;
    self.into_sub_image(Rect::new(Point::new(0, n), Size::new(width, new_height)))
  }

  #[must_use]
  pub fn discard_left_columns(self, n: u32) -> Self {
    let Size { width, height } = self.bounds.size;
    assert!(n < width, "cannot discard all columns from view");
    let new_width = width - n;
    self.into_sub_image(Rect::new(Point::new(n, 0), Size::new(new_width, height)))
  }

  #[must_use]
  pub fn crop(self, rect: Rect<u32>) -> Self {
    assert!(rect.size.width > 0, "crop rect must be non-empty and within view bounds (width == 0)");
    assert!(
      rect.size.height > 0,
      "crop rect must be non-empty and within view bounds (height == 0)"
    );
    assert!(
      rect.origin.x.saturating_add(rect.size.width) <= self.bounds.size.width,
      "crop rect must be non-empty and within view bounds (x overflow)"
    );
    assert!(
      rect.origin.y.saturating_add(rect.size.height) <= self.bounds.size.height,
      "crop rect must be non-empty and within view bounds (y overflow)"
    );
    self.into_sub_image(rect)
  }

  fn into_sub_image(self, rect: Rect<u32>) -> Self {
    let offset = (rect.origin.y as usize) * self.stride + (rect.origin.x as usize);
    let origin =
      Point::new(self.bounds.origin.x + rect.origin.x, self.bounds.origin.y + rect.origin.y);
    Self {
      image: self.image,
      start_offset: self.start_offset + offset,
      stride: self.stride,
      bounds: Rect::new(origin, rect.size),
    }
  }
}

const fn is_valid_tile_step(step: u8) -> bool {
  step.is_power_of_two() && (step as u32) <= DIRTY_TILE_SIZE
}

// Single-pass `flat_map` into pre-reserved `destination` avoids double-copying through a stack
// buffer (empirically ~46% faster at 2880x2880 `--release` than a 4 KiB `[[u8; 4]; 1024]` chunk).
fn append_slice_le_bytes(source: &[AtomicU32], destination: &mut Vec<u8>) {
  destination.extend(source.iter().flat_map(|pixel| pixel.load(Ordering::Relaxed).to_le_bytes()));
}

const fn split_aligned_midpoint(length: u32, align: u32) -> u32 {
  assert!(align > 0, "split alignment must be non-zero");
  assert!(length > align, "cannot split axis with length <= alignment");
  if align == 1 {
    return length.div_ceil(2);
  }
  let align_u64 = align as u64;
  // For all integers `length >= align + 1`, `align <= floor(length/2) + floor(align/2) <= length -
  // 1`, so rounding to the nearest multiple of `align` stays strictly within `align..length`.
  #[expect(
    clippy::cast_possible_truncation,
    reason = "nearest multiple of align is bounded strictly below length (u32)"
  )]
  {
    (((length as u64 / 2 + align_u64 / 2) / align_u64) * align_u64) as u32
  }
}

#[cfg(test)]
#[path = "safe_image/pan_shift_test.rs"]
mod pan_shift_test;
#[cfg(test)]
#[path = "safe_image_test.rs"]
mod tests;
