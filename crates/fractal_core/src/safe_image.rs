use std::cell::Cell;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::geometry::{Point, Rect, Size};
use crate::palette::Rgb;

pub const DIRTY_TILE_SIZE: u32 = 64;
const DIRTY_TILE_SHIFT: u32 = 6;
const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  const fn assert_send<T: Send>() {}
  assert!(usize::BITS >= u32::BITS);
  assert!((1_u32 << DIRTY_TILE_SHIFT) == DIRTY_TILE_SIZE);
  assert_send_sync::<SafeImage>();
  assert_send_sync::<SafeImageView>();
  assert_send::<DirtyTileBatch<'_>>();
};

/// A lock-free image buffer backed by `AtomicU32` pixels and a `64x64`-tile atomic dirty bitmask
/// (`<= 1 KiB` up to 8K).
///
/// `proof-ref: concurrency_01#lock-free-tile-release-acquire-ordering`
#[derive(Debug)]
pub struct SafeImage {
  size: Size<u32>,
  tiles_x: u32,
  tiles_y: u32,
  buffer: Box<[AtomicU32]>,
  dirty_tiles: Box<[AtomicU64]>,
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
    Self { size, tiles_x, tiles_y, buffer, dirty_tiles }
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

  /// Zeroes all pixels (`alpha = 0`) and clears dirty-tile bits when the caller holds exclusive
  /// ownership (`Arc::get_mut`), eliminating stale-pose pixels before a new render starts.
  pub fn clear(&mut self) {
    for pixel in &mut self.buffer {
      *pixel.get_mut() = 0;
    }
    for word in &mut self.dirty_tiles {
      *word.get_mut() = 0;
    }
  }

  /// Clears all dirty-tile bits when starting a fresh render after cancelled workers have drained.
  pub fn clear_dirty_tiles(&self) {
    for word in &self.dirty_tiles {
      word.store(0, Ordering::Relaxed);
    }
  }

  /// Marks every valid `64x64` tile dirty (e.g., to trigger a full refresh for a newly connected
  /// client).
  pub fn mark_all_dirty(&self) {
    let tile_count = usize::try_from(u64::from(self.tiles_x) * u64::from(self.tiles_y))
      .expect("tile count fits in usize");
    let full_words = tile_count / (u64::BITS as usize);
    let remainder = tile_count % (u64::BITS as usize);
    // Use atomic RMW `fetch_or` rather than `store` so concurrent worker release sequences are
    // preserved.
    for word in &self.dirty_tiles[..full_words] {
      word.fetch_or(u64::MAX, Ordering::Release);
    }
    if remainder > 0 {
      self.dirty_tiles[full_words].fetch_or((1_u64 << remainder) - 1, Ordering::Release);
    }
  }

  /// Atomically drains every dirty `64x64` tile (`Ordering::Acquire`), merges contiguous
  /// horizontal runs and matching vertical spans into maximal disjoint pixel rectangles, and
  /// invokes `visit` with each clipped rectangle.
  pub fn drain_dirty_tiles(&self, mut visit: impl FnMut(Rect<u32>)) {
    let tiles_x = self.tiles_x;
    let mut merger = DirtyRectMerger::new(self.size);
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
        merger.push_tile(tile_index % tiles_x, tile_index / tiles_x, &mut visit);
      }
    }
    merger.finish(&mut visit);
  }

  /// Copies row-major RGBA pixels inside `rect` directly into little-endian 4-byte wire words
  /// (`Ordering::Relaxed`).
  pub fn copy_rect_le_bytes(&self, rect: Rect<u32>, destination: &mut [[u8; 4]]) {
    let area = self.assert_rect_in_bounds(rect);
    assert_eq!(destination.len(), area, "destination word slice must match copy rect area");

    let width = rect.size.width as usize;
    let stride = self.size.width as usize;
    let mut offset = (rect.origin.y as usize) * stride + (rect.origin.x as usize);
    if width == stride {
      for (pixel, out) in self.buffer[offset..offset + area].iter().zip(destination) {
        *out = pixel.load(Ordering::Relaxed).to_le_bytes();
      }
      return;
    }
    for destination_row in destination.chunks_exact_mut(width) {
      for (pixel, out) in self.buffer[offset..offset + width].iter().zip(destination_row) {
        *out = pixel.load(Ordering::Relaxed).to_le_bytes();
      }
      offset += stride;
    }
  }

  /// Appends row-major RGBA pixels inside `rect` directly onto `destination` as little-endian
  /// bytes (`Ordering::Relaxed`) without pre-zeroing buffer slack.
  pub fn append_rect_le_bytes(&self, rect: Rect<u32>, destination: &mut Vec<u8>) {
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
  const fn dirty_tile_bit(&self, tile_column: u32, tile_row: u32) -> (usize, u64) {
    let tile_index = (tile_row as usize) * (self.tiles_x as usize) + (tile_column as usize);
    (tile_index >> 6, 1_u64 << (tile_index & 63))
  }
}

/// Zero-allocation per-worker accumulator that coalesces `64x64` dirty-tile bits into one `Release`
/// RMW per batch.
///
/// Automatically flushes any remaining dirty bits on drop so early returns (`Cancel`, `Split`,
/// `Yield`) never drop updates.
#[derive(Debug)]
#[must_use]
pub struct DirtyTileBatch<'a> {
  image: &'a SafeImage,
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
  const fn new(image: &'a SafeImage) -> Self {
    Self { image, word_index: Cell::new(0), mask: Cell::new(0) }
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
    let (word_index, bit) = self.image.dirty_tile_bit(tile_column, tile_row);
    let current_mask = self.mask.get();
    if self.word_index.get() == word_index {
      self.mask.set(current_mask | bit);
      return;
    }
    if current_mask != 0 {
      self.image.dirty_tiles[self.word_index.get()].fetch_or(current_mask, Ordering::Release);
    }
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

  pub fn dirty_batch(&self) -> DirtyTileBatch<'_> {
    DirtyTileBatch::new(&self.image)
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
  pub const fn can_split_aligned(&self, align: u32) -> bool {
    assert!(align > 0, "split alignment must be non-zero");
    self.bounds.size.width > align || self.bounds.size.height > align
  }

  #[must_use]
  pub fn split_longest_axis(self) -> (Self, Self) {
    if self.is_landscape() { self.split_vertically() } else { self.split_horizontally() }
  }

  #[must_use]
  pub fn split_longest_axis_aligned(self, align: u32) -> (Self, Self) {
    if self.is_landscape() {
      self.split_vertically_aligned(align)
    } else {
      self.split_horizontally_aligned(align)
    }
  }

  #[must_use]
  pub const fn is_landscape(&self) -> bool {
    self.bounds.size.width >= self.bounds.size.height
  }

  #[must_use]
  pub fn split_horizontally(self) -> (Self, Self) {
    let Size { width, height } = self.bounds.size;
    assert!(height >= 2, "cannot split view with height < 2 horizontally");
    let h1 = height.div_ceil(2);
    let h2 = height - h1;
    let top = self.clone().into_sub_image(Rect::new(Point::new(0, 0), Size::new(width, h1)));
    let bottom = self.into_sub_image(Rect::new(Point::new(0, h1), Size::new(width, h2)));
    (top, bottom)
  }

  #[must_use]
  pub fn split_horizontally_aligned(self, align: u32) -> (Self, Self) {
    let Size { width, height } = self.bounds.size;
    let h1 = split_aligned_midpoint(height, align);
    let h2 = height - h1;
    let top = self.clone().into_sub_image(Rect::new(Point::new(0, 0), Size::new(width, h1)));
    let bottom = self.into_sub_image(Rect::new(Point::new(0, h1), Size::new(width, h2)));
    (top, bottom)
  }

  #[must_use]
  pub fn split_vertically(self) -> (Self, Self) {
    let Size { width, height } = self.bounds.size;
    assert!(width >= 2, "cannot split view with width < 2 vertically");
    let w1 = width.div_ceil(2);
    let w2 = width - w1;
    let left = self.clone().into_sub_image(Rect::new(Point::new(0, 0), Size::new(w1, height)));
    let right = self.into_sub_image(Rect::new(Point::new(w1, 0), Size::new(w2, height)));
    (left, right)
  }

  #[must_use]
  pub fn split_vertically_aligned(self, align: u32) -> (Self, Self) {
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TileRun {
  column_start: u32,
  column_end: u32,
  row_start: u32,
  row_end: u32,
}

struct DirtyRectMerger {
  image_size: Size<u32>,
  active_runs: Vec<TileRun>,
  next_runs: Vec<TileRun>,
  active_row: u32,
  pending: Option<(u32, u32, u32)>,
}

impl DirtyRectMerger {
  const fn new(image_size: Size<u32>) -> Self {
    Self {
      image_size,
      active_runs: Vec::new(),
      next_runs: Vec::new(),
      active_row: 0,
      pending: None,
    }
  }

  fn push_tile(&mut self, tile_column: u32, tile_row: u32, visit: &mut impl FnMut(Rect<u32>)) {
    let Some((pending_row, column_start, column_end)) = self.pending else {
      self.pending = Some((tile_row, tile_column, tile_column + 1));
      return;
    };
    if tile_row == pending_row && tile_column == column_end {
      self.pending = Some((pending_row, column_start, column_end + 1));
      return;
    }
    self.push_row_run(column_start, column_end, pending_row);
    if tile_row > pending_row {
      self.commit_row(pending_row, visit);
    }
    self.pending = Some((tile_row, tile_column, tile_column + 1));
  }

  fn finish(mut self, visit: &mut impl FnMut(Rect<u32>)) {
    if let Some((pending_row, column_start, column_end)) = self.pending.take() {
      if self.active_runs.is_empty() && self.next_runs.is_empty() {
        emit_tile_run(
          self.image_size,
          TileRun { column_start, column_end, row_start: pending_row, row_end: pending_row + 1 },
          visit,
        );
        return;
      }
      self.push_row_run(column_start, column_end, pending_row);
      self.commit_row(pending_row, visit);
    }
    for run in self.active_runs {
      emit_tile_run(self.image_size, run, visit);
    }
  }

  fn push_row_run(&mut self, column_start: u32, column_end: u32, row: u32) {
    self.next_runs.push(TileRun { column_start, column_end, row_start: row, row_end: row + 1 });
  }

  fn commit_row(&mut self, row: u32, visit: &mut impl FnMut(Rect<u32>)) {
    if !self.active_runs.is_empty() && self.active_row + 1 != row {
      for run in self.active_runs.drain(..) {
        emit_tile_run(self.image_size, run, visit);
      }
    }

    let mut active_cursor = 0_usize;
    for next in &mut self.next_runs {
      while active_cursor < self.active_runs.len()
        && self.active_runs[active_cursor].column_start < next.column_start
      {
        emit_tile_run(self.image_size, self.active_runs[active_cursor], visit);
        active_cursor += 1;
      }
      if active_cursor < self.active_runs.len() {
        let active = self.active_runs[active_cursor];
        if active.column_start == next.column_start && active.column_end == next.column_end {
          next.row_start = active.row_start;
          active_cursor += 1;
        }
      }
    }
    for &run in &self.active_runs[active_cursor..] {
      emit_tile_run(self.image_size, run, visit);
    }

    self.active_runs.clear();
    std::mem::swap(&mut self.active_runs, &mut self.next_runs);
    self.active_row = row;
  }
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
  let max_split = ((length - 1) / align) * align;
  let align_u64 = align as u64;
  let ideal = ((length as u64 / 2 + align_u64 / 2) / align_u64) * align_u64;
  #[expect(
    clippy::cast_possible_truncation,
    reason = "clamped between align and max_split < length, both u32"
  )]
  if ideal < align_u64 {
    align
  } else if ideal > max_split as u64 {
    max_split
  } else {
    ideal as u32
  }
}

fn emit_tile_run(image_size: Size<u32>, run: TileRun, visit: &mut impl FnMut(Rect<u32>)) {
  let x = run.column_start * DIRTY_TILE_SIZE;
  let y = run.row_start * DIRTY_TILE_SIZE;
  let end_x = run.column_end.saturating_mul(DIRTY_TILE_SIZE).min(image_size.width);
  let end_y = run.row_end.saturating_mul(DIRTY_TILE_SIZE).min(image_size.height);
  visit(Rect::new(Point::new(x, y), Size::new(end_x - x, end_y - y)));
}

#[cfg(test)]
#[path = "safe_image_test.rs"]
mod tests;
