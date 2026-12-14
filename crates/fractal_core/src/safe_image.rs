use std::cell::Cell;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::cartesian_space::{Point, Rect, Size};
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
/// See `doc-ref: concurrency_01_atomics_and_tiles.md#lock-free-tile-release-acquire-ordering`.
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
    assert!(size.width > 0 && size.height > 0, "image dimensions must be non-zero");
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

  #[must_use]
  pub const fn pixel_count(&self) -> usize {
    self.buffer.len()
  }

  pub fn pixels(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
    self.buffer.iter().map(|pixel| pixel.load(Ordering::Relaxed))
  }

  #[must_use]
  pub const fn size(&self) -> Size<u32> {
    self.size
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

  /// Atomically drains every dirty `64x64` tile and invokes `visit` with its clipped pixel
  /// rectangle.
  pub fn drain_dirty_tiles(&self, mut visit: impl FnMut(Rect<u32>)) {
    let tiles_x = self.tiles_x;
    for (word_idx, word) in self.dirty_tiles.iter().enumerate() {
      let mut bits = word.swap(0, Ordering::Acquire);
      if bits == 0 {
        continue;
      }
      let base = word_idx * (u64::BITS as usize);
      while bits != 0 {
        let bit = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        #[expect(
          clippy::cast_possible_truncation,
          reason = "tile index fits in u32 for valid image dimensions"
        )]
        let tile_index = (base + bit) as u32;
        let tx = tile_index % tiles_x;
        let ty = tile_index / tiles_x;
        let x = tx * DIRTY_TILE_SIZE;
        let y = ty * DIRTY_TILE_SIZE;
        let width = (self.size.width - x).min(DIRTY_TILE_SIZE);
        let height = (self.size.height - y).min(DIRTY_TILE_SIZE);
        visit(Rect::new(Point::new(x, y), Size::new(width, height)));
      }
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

  #[inline]
  const fn dirty_tile_bit(&self, tx: u32, ty: u32) -> (usize, u64) {
    let tile_index = (ty as usize) * (self.tiles_x as usize) + (tx as usize);
    (tile_index >> 6, 1_u64 << (tile_index & 63))
  }

  #[cfg(test)]
  const fn tile_grid_size(&self) -> Size<u32> {
    Size::new(self.tiles_x, self.tiles_y)
  }

  #[cfg(test)]
  const fn dirty_bitmask_bytes(&self) -> usize {
    self.dirty_tiles.len() * size_of::<AtomicU64>()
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
    let col_start = rect.origin.x >> DIRTY_TILE_SHIFT;
    let col_end = (rect.origin.x + rect.size.width - 1) >> DIRTY_TILE_SHIFT;
    let row_start = rect.origin.y >> DIRTY_TILE_SHIFT;
    let row_end = (rect.origin.y + rect.size.height - 1) >> DIRTY_TILE_SHIFT;
    for row in row_start..=row_end {
      for col in col_start..=col_end {
        self.record_tile(col, row);
      }
    }
  }

  #[inline]
  fn record_tile(&self, tx: u32, ty: u32) {
    let (word_idx, bit) = self.image.dirty_tile_bit(tx, ty);
    let current_mask = self.mask.get();
    if self.word_index.get() == word_idx {
      self.mask.set(current_mask | bit);
      return;
    }
    if current_mask != 0 {
      self.image.dirty_tiles[self.word_index.get()].fetch_or(current_mask, Ordering::Release);
    }
    self.word_index.set(word_idx);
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
    let color_val = color.to_u32();

    let mut offset = self.start_offset + (y as usize) * self.stride + (x as usize);
    for _ in 0..height {
      for pixel in &self.image.buffer[offset..offset + width] {
        pixel.store(color_val, Ordering::Relaxed);
      }
      offset += self.stride;
    }
    batch.record_rect(Rect::new(
      Point::new(self.bounds.origin.x + x, self.bounds.origin.y + y),
      Size::new(clipped_width, clipped_height),
    ));
  }

  #[must_use]
  pub fn split_longest_axis(self) -> (Self, Self) {
    if self.is_landscape() { self.split_vertically() } else { self.split_horizontally() }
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
    assert!(
      rect.size.width > 0
        && rect.size.height > 0
        && rect.origin.x.saturating_add(rect.size.width) <= self.bounds.size.width
        && rect.origin.y.saturating_add(rect.size.height) <= self.bounds.size.height,
      "crop rect must be non-empty and within view bounds"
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

#[cfg(test)]
mod tests {
  use super::*;

  const RED: Rgb = Rgb::new(255, 0, 0);
  const GREEN: Rgb = Rgb::new(0, 255, 0);
  const BLUE: Rgb = Rgb::new(0, 0, 255);
  const WHITE: Rgb = Rgb::new(255, 255, 255);

  fn image_buffer<const W: usize, const H: usize>(grid: [[u32; W]; H]) -> Vec<u32> {
    grid.into_iter().flatten().collect()
  }

  fn snapshot(image: &SafeImage) -> Vec<u32> {
    image.pixels().collect()
  }

  #[test]
  #[should_panic(expected = "image dimensions must be non-zero")]
  fn test_zero_dimension_panics() {
    drop(SafeImage::new(Size::new(0, 4)));
  }

  #[test]
  fn test_split() {
    let size = Size::new(9, 7);
    let image = Arc::new(SafeImage::new(size));
    assert_eq!(image.pixel_count(), 63);
    let view = image.as_view();

    assert!(view.is_landscape());
    let (left, right) = view.split_vertically();

    assert_eq!(left.bounds(), Rect::new(Point::new(0, 0), Size::new(5, 7)));
    assert_eq!(right.bounds(), Rect::new(Point::new(5, 0), Size::new(4, 7)));

    assert!(!right.is_landscape());
    let (top_right, bottom_right) = right.split_horizontally();

    assert_eq!(top_right.bounds(), Rect::new(Point::new(5, 0), Size::new(4, 4)));
    assert_eq!(bottom_right.bounds(), Rect::new(Point::new(5, 4), Size::new(4, 3)));
  }

  #[test]
  fn test_set_pixel() {
    let image = Arc::new(SafeImage::new(Size::new(4, 4)));
    let batch = DirtyTileBatch::new(&image);
    let view = image.as_view();

    let (left, right) = view.split_vertically();
    let (top_left, bottom_left) = left.split_horizontally();
    let (top_right, bottom_right) = right.split_horizontally();

    top_left.set_pixel(Point::new(0, 0), RED, &batch);
    top_left.set_pixel(Point::new(1, 1), RED, &batch);
    top_right.set_pixel(Point::new(1, 0), GREEN, &batch);
    top_right.set_pixel(Point::new(0, 1), GREEN, &batch);
    bottom_left.set_pixel(Point::new(0, 0), BLUE, &batch);
    bottom_left.set_pixel(Point::new(1, 1), BLUE, &batch);
    bottom_right.set_pixel(Point::new(1, 0), WHITE, &batch);
    bottom_right.set_pixel(Point::new(0, 1), WHITE, &batch);

    let expected = image_buffer([
      [RED.to_u32(), 0, 0, GREEN.to_u32()],
      [0, RED.to_u32(), GREEN.to_u32(), 0],
      [BLUE.to_u32(), 0, 0, WHITE.to_u32()],
      [0, BLUE.to_u32(), WHITE.to_u32(), 0],
    ]);

    assert_eq!(snapshot(&image), expected);
  }

  #[test]
  fn test_fill_rect_and_out_of_bounds_clipping() {
    let image = Arc::new(SafeImage::new(Size::new(5, 5)));
    let view = image.as_view();
    let batch = view.dirty_batch();

    view.fill_rect(Rect::new(Point::new(1, 1), Size::new(4, 4)), RED, &batch);
    view.fill_rect(Rect::new(Point::new(2, 2), Size::new(2, 2)), BLUE, &batch);
    view.fill_rect(Rect::new(Point::new(10, 10), Size::new(4, 4)), GREEN, &batch);

    let expected = image_buffer([
      [0, 0, 0, 0, 0],
      [0, RED.to_u32(), RED.to_u32(), RED.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), BLUE.to_u32(), BLUE.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), BLUE.to_u32(), BLUE.to_u32(), RED.to_u32()],
      [0, RED.to_u32(), RED.to_u32(), RED.to_u32(), RED.to_u32()],
    ]);

    assert_eq!(snapshot(&image), expected);
  }

  #[test]
  fn test_discard() {
    let image = Arc::new(SafeImage::new(Size::new(4, 4)));
    let batch = DirtyTileBatch::new(&image);
    let view = image.as_view();

    let bottom = view.discard_top_rows(1);
    assert_eq!(bottom.bounds(), Rect::new(Point::new(0, 1), Size::new(4, 3)));

    let right = bottom.discard_left_columns(2);
    assert_eq!(right.bounds(), Rect::new(Point::new(2, 1), Size::new(2, 3)));
    right.set_pixel(Point::new(0, 0), RED, &batch);
    assert_eq!(snapshot(&image)[6], RED.to_u32());

    let cropped = right.crop(Rect::new(Point::new(1, 1), Size::new(1, 2)));
    assert_eq!(cropped.bounds(), Rect::new(Point::new(3, 2), Size::new(1, 2)));
    cropped.set_pixel(Point::new(0, 1), BLUE, &batch);
    assert_eq!(snapshot(&image)[15], BLUE.to_u32());
  }

  #[test]
  #[should_panic(expected = "crop rect must be non-empty and within view bounds")]
  fn test_crop_out_of_bounds_panics() {
    let image = Arc::new(SafeImage::new(Size::new(4, 4)));
    drop(image.as_view().crop(Rect::new(Point::new(2, 2), Size::new(3, 2))));
  }

  #[test]
  fn test_recursive_partition_is_disjoint_and_exhaustive() {
    for size in [Size::new(17, 13), Size::new(65, 3)] {
      for target_tiles in [1_usize, 3, 7, 16] {
        let image = Arc::new(SafeImage::new(size));
        let mut views = vec![image.as_view()];
        while views.len() < target_tiles {
          let (index, _) = views
            .iter()
            .enumerate()
            .max_by_key(|(_, view)| view.bounds().size.area())
            .expect("non-empty views");
          if views[index].bounds().size.area() <= 1 {
            break;
          }
          let view = views.remove(index);
          let (first, second) = view.split_longest_axis();
          views.push(first);
          views.push(second);
        }

        let total_area: u64 = views.iter().map(|view| view.bounds().size.area()).sum();
        assert_eq!(total_area, size.area());

        for (tile_index, view) in views.iter().enumerate() {
          let batch = view.dirty_batch();
          let marker =
            Rgb::new(u8::try_from(tile_index + 1).expect("tile marker fits in u8"), 0, 0);
          for y in 0..view.bounds().size.height {
            for x in 0..view.bounds().size.width {
              let global_index = view.start_offset + (y as usize) * view.stride + (x as usize);
              assert_eq!(image.buffer[global_index].load(Ordering::Relaxed), 0);
              view.set_pixel(Point::new(x, y), marker, &batch);
            }
          }
        }

        assert!(image.pixels().all(|pixel| pixel != 0));
      }
    }
  }

  #[test]
  fn test_dirty_tile_bitmask_tracks_clipped_tiles_and_drains_cleanly() {
    let image = Arc::new(SafeImage::new(Size::new(130, 70)));
    assert_eq!(image.tile_grid_size(), Size::new(3, 2));
    assert_eq!(image.dirty_bitmask_bytes(), 8);

    let mut drained = Vec::new();
    image.drain_dirty_tiles(|tile| drained.push(tile));
    assert_eq!(drained, []);

    let view = image.as_view();
    {
      let batch = view.dirty_batch();
      // Single pixel inside edge tile (2, 1) -> global (128, 65).
      view.set_pixel(Point::new(128, 65), RED, &batch);
      // Rect crossing tiles (0, 0) and (1, 0).
      view.fill_rect(Rect::new(Point::new(62, 10), Size::new(6, 4)), BLUE, &batch);
    }

    image.drain_dirty_tiles(|tile| drained.push(tile));
    assert_eq!(
      drained,
      vec![
        Rect::new(Point::new(0, 0), Size::new(64, 64)),
        Rect::new(Point::new(64, 0), Size::new(64, 64)),
        Rect::new(Point::new(128, 64), Size::new(2, 6)),
      ]
    );

    drained.clear();
    image.drain_dirty_tiles(|tile| drained.push(tile));
    assert_eq!(drained, []);

    image.mark_all_dirty();
    image.drain_dirty_tiles(|tile| drained.push(tile));
    assert_eq!(drained.len(), 6);
    assert_eq!(drained[5], Rect::new(Point::new(128, 64), Size::new(2, 6)));
  }

  #[test]
  fn test_dirty_tile_bitmask_fits_in_one_kib_at_8k() {
    // 7680x4320 -> 120 x 68 = 8,160 tiles -> 128 u64 words = 1,024 bytes (1 KiB).
    let tiles_x = 7_680_u32.div_ceil(DIRTY_TILE_SIZE);
    let tiles_y = 4_320_u32.div_ceil(DIRTY_TILE_SIZE);
    let words = ((tiles_x * tiles_y) as usize).div_ceil(u64::BITS as usize);
    assert_eq!(words * size_of::<AtomicU64>(), 1_024);

    // Multi-word bitmask (> 64 tiles): 4160x1 -> 65x1 = 65 tiles -> 2 u64 words = 16 bytes.
    let image = Arc::new(SafeImage::new(Size::new(4_160, 1)));
    assert_eq!(image.tile_grid_size(), Size::new(65, 1));
    assert_eq!(image.dirty_bitmask_bytes(), 16);
    let large_view = image.as_view();
    {
      let batch = large_view.dirty_batch();
      large_view.set_pixel(Point::new(4_159, 0), GREEN, &batch);
    }
    let mut drained = Vec::new();
    image.drain_dirty_tiles(|tile| drained.push(tile));
    assert_eq!(drained, vec![Rect::new(Point::new(4_096, 0), Size::new(64, 1))]);
  }

  #[test]
  fn test_dirty_tile_batch_coalesces_word_updates_flushes_on_word_switch_and_drop() {
    let image = Arc::new(SafeImage::new(Size::new(4_160, 1)));
    let view = image.as_view();

    {
      let batch = view.dirty_batch();
      // Tile (0, 0) and tile (1, 0) both live in dirty word 0; buffered locally until word switch
      // or flush.
      view.set_pixel(Point::new(1, 0), RED, &batch);
      view.set_pixel(Point::new(70, 0), GREEN, &batch);

      let mut drained = Vec::new();
      image.drain_dirty_tiles(|tile| drained.push(tile));
      assert_eq!(drained, []);

      // Tile (64, 0) lives in dirty word 1, flushing word 0 immediately while buffering word 1
      // until drop.
      view.set_pixel(Point::new(4_159, 0), BLUE, &batch);
      image.drain_dirty_tiles(|tile| drained.push(tile));
      assert_eq!(
        drained,
        vec![
          Rect::new(Point::new(0, 0), Size::new(64, 1)),
          Rect::new(Point::new(64, 0), Size::new(64, 1))
        ]
      );
    }

    let mut after_drop = Vec::new();
    image.drain_dirty_tiles(|tile| after_drop.push(tile));
    assert_eq!(after_drop, vec![Rect::new(Point::new(4_096, 0), Size::new(64, 1))]);

    {
      let batch = view.dirty_batch();
      view.fill_rect(Rect::new(Point::new(62, 0), Size::new(6, 1)), RED, &batch);
      let mut before_flush = Vec::new();
      image.drain_dirty_tiles(|tile| before_flush.push(tile));
      assert_eq!(before_flush, []);
    }
    let mut after_rect_drop = Vec::new();
    image.drain_dirty_tiles(|tile| after_rect_drop.push(tile));
    assert_eq!(
      after_rect_drop,
      vec![
        Rect::new(Point::new(0, 0), Size::new(64, 1)),
        Rect::new(Point::new(64, 0), Size::new(64, 1))
      ]
    );
  }

  #[test]
  fn test_concurrent_dirty_tile_batching_and_drain_preserve_all_pixels() {
    let size = Size::new(70, 8);
    let image = Arc::new(SafeImage::new(size));
    let (left, right) = image.as_view().split_vertically();
    let left_width = left.bounds().size.width;
    let expected_pixels: Vec<u32> = (0..size.height)
      .flat_map(|_| {
        (0..size.width).map(move |x| if x < left_width { RED.to_u32() } else { BLUE.to_u32() })
      })
      .collect();

    let writer_a = std::thread::spawn(move || {
      let batch = left.dirty_batch();
      for y in 0..left.bounds().size.height {
        for x in 0..left.bounds().size.width {
          left.set_pixel(Point::new(x, y), RED, &batch);
        }
        batch.flush();
      }
    });
    let writer_b = std::thread::spawn(move || {
      let batch = right.dirty_batch();
      for y in (0..right.bounds().size.height).step_by(2) {
        right.fill_rect(
          Rect::new(Point::new(0, y), Size::new(right.bounds().size.width, 2)),
          BLUE,
          &batch,
        );
      }
    });
    let refresh_image = Arc::clone(&image);
    let refresher = std::thread::spawn(move || {
      for _ in 0..4 {
        refresh_image.mark_all_dirty();
        std::thread::yield_now();
      }
    });

    let mut mirrored = vec![0_u32; expected_pixels.len()];
    let copy_dirty = |image: &SafeImage, mirrored: &mut [u32]| {
      image.drain_dirty_tiles(|tile| {
        let stride = image.size().width as usize;
        for y in tile.origin.y..(tile.origin.y + tile.size.height) {
          let row = (y as usize) * stride;
          for x in tile.origin.x..(tile.origin.x + tile.size.width) {
            let idx = row + (x as usize);
            mirrored[idx] = image.buffer[idx].load(Ordering::Relaxed);
          }
        }
      });
    };

    while !writer_a.is_finished() || !writer_b.is_finished() || !refresher.is_finished() {
      copy_dirty(&image, &mut mirrored);
      std::thread::yield_now();
    }
    writer_a.join().expect("writer_a completes");
    writer_b.join().expect("writer_b completes");
    refresher.join().expect("refresher completes");
    copy_dirty(&image, &mut mirrored);

    assert_eq!(mirrored, expected_pixels);
  }
}
