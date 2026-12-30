#[cfg(not(miri))]
use proptest::prelude::*;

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
fn zero_dimension_panics() {
  drop(SafeImage::new(Size::new(0, 4)));
}

#[test]
fn split() {
  let size = Size::new(9, 7);
  let image = Arc::new(SafeImage::new(size));
  assert_eq!(image.pixels().len(), 63);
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
fn split_aligned_keeps_tile_boundaries_and_balanced_midpoints() {
  let small = Arc::new(SafeImage::new(Size::new(64, 64)));
  assert!(!small.as_view().can_split_aligned(DIRTY_TILE_SIZE));
  assert!(small.as_view().can_split_aligned(1));

  let odd = Arc::new(SafeImage::new(Size::new(130, 100)));
  let (left, right) = odd.as_view().split_longest_axis_aligned(DIRTY_TILE_SIZE);
  assert_eq!(left.bounds(), Rect::new(Point::new(0, 0), Size::new(64, 100)));
  assert_eq!(right.bounds(), Rect::new(Point::new(64, 0), Size::new(66, 100)));

  let (top, bottom) = right.split_longest_axis_aligned(DIRTY_TILE_SIZE);
  assert_eq!(top.bounds(), Rect::new(Point::new(64, 0), Size::new(66, 64)));
  assert_eq!(bottom.bounds(), Rect::new(Point::new(64, 64), Size::new(66, 36)));

  let full_hd = Arc::new(SafeImage::new(Size::new(1_920, 1_080)));
  let (hd_left, hd_right) = full_hd.as_view().split_longest_axis_aligned(DIRTY_TILE_SIZE);
  assert_eq!(hd_left.bounds().size, Size::new(960, 1_080));
  assert_eq!(hd_right.bounds().origin, Point::new(960, 0));
  let (hd_top, hd_bottom) = hd_left.split_longest_axis_aligned(DIRTY_TILE_SIZE);
  assert_eq!(hd_top.bounds().size, Size::new(960, 512));
  assert_eq!(hd_bottom.bounds().size, Size::new(960, 568));
}

#[test]
fn set_pixel() {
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
  let atomic_words: Vec<u32> =
    image.as_atomic_slice().iter().map(|word| word.load(Ordering::Relaxed)).collect();
  assert_eq!(atomic_words, expected);
}

#[test]
fn fill_rect_and_out_of_bounds_clipping() {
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
fn discard() {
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
fn crop_out_of_bounds_panics() {
  let image = Arc::new(SafeImage::new(Size::new(4, 4)));
  drop(image.as_view().crop(Rect::new(Point::new(2, 2), Size::new(3, 2))));
}

#[test]
fn append_rect_le_bytes_reads_clipped_edge_tiles() {
  let image = Arc::new(SafeImage::new(Size::new(66, 66)));
  let mut tiles = Vec::new();
  image.drain_dirty_tiles(|tile| tiles.push(tile));
  assert_eq!(tiles, []);

  let view = image.as_view();
  let batch = view.dirty_batch();
  view.set_pixel(Point::new(64, 64), RED, &batch);
  view.set_pixel(Point::new(65, 64), BLUE, &batch);
  view.set_pixel(Point::new(64, 65), GREEN, &batch);
  view.set_pixel(Point::new(65, 65), Rgb::WHITE, &batch);
  drop(batch);

  image.drain_dirty_tiles(|tile| tiles.push(tile));
  assert_eq!(tiles, [Rect::new(Point::new(64, 64), Size::new(2, 2))]);
  let mut out = Vec::new();
  image.append_rect_le_bytes(tiles[0], &mut out);
  assert_eq!(
    out.as_slice(),
    [
      RED.to_u32().to_le_bytes(),
      BLUE.to_u32().to_le_bytes(),
      GREEN.to_u32().to_le_bytes(),
      Rgb::WHITE.to_u32().to_le_bytes(),
    ]
    .as_flattened()
  );
}

#[test]
fn recursive_partition_is_disjoint_and_exhaustive() {
  for size in [Size::new(17, 13), Size::new(65, 3)] {
    for target_tiles in [1_usize, 3, 7, 16] {
      let image = Arc::new(SafeImage::new(size));
      let mut views = vec![image.as_view()];
      while views.len() < target_tiles {
        let (index, _) =
          views.iter().enumerate().max_by_key(|(_, view)| view.bounds().size.area()).unwrap();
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
        let marker = Rgb::new(u8::try_from(tile_index + 1).expect("tile marker fits in u8"), 0, 0);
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
fn dirty_tile_bitmask_tracks_clipped_tiles_and_drains_cleanly() {
  let image = Arc::new(SafeImage::new(Size::new(130, 70)));
  assert_eq!(Size::new(image.tiles_x, image.tiles_y), Size::new(3, 2));
  assert_eq!(image.dirty_tiles.len() * size_of::<AtomicU64>(), 8);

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
      Rect::new(Point::new(0, 0), Size::new(128, 64)),
      Rect::new(Point::new(128, 64), Size::new(2, 6)),
    ]
  );

  drained.clear();
  image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(drained, []);

  image.mark_all_dirty();
  image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(drained, vec![Rect::new(Point::new(0, 0), Size::new(130, 70))]);

  // Exact 64-px tile-aligned rect must mark only tile (0, 0) without spilling into tile (1, 0).
  let aligned_image = Arc::new(SafeImage::new(Size::new(128, 128)));
  let aligned_view = aligned_image.as_view();
  {
    let batch = aligned_view.dirty_batch();
    aligned_view.fill_rect(Rect::new(Point::new(0, 0), Size::new(64, 64)), RED, &batch);
  }
  drained.clear();
  aligned_image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(drained, vec![Rect::new(Point::new(0, 0), Size::new(64, 64))]);
}

#[test]
fn clear_zeroes_pixels_and_resets_dirty_tiles() {
  let mut image = Arc::new(SafeImage::new(Size::new(130, 70)));
  {
    let view = image.as_view();
    let batch = view.dirty_batch();
    view.fill_rect(Rect::new(Point::new(0, 0), Size::new(130, 70)), RED, &batch);
  }
  assert!(image.pixels().all(|pixel| pixel == RED.to_u32()));

  Arc::get_mut(&mut image).expect("exclusive image handle").clear();
  assert!(image.pixels().all(|pixel| pixel == 0));
  let mut drained = Vec::new();
  image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(drained, []);
}

#[test]
fn drain_dirty_tiles_merges_horizontal_and_matching_vertical_runs() {
  // 256x256 -> 4x4 tile grid.
  // Row 0: cols 0..3 -> (0, 0, 192, 64)
  // Row 1: cols 0..1 and 2..3 (splits active 0..3 run!)
  // Row 2: cols 0..1 and 2..3 (extends both vertically across rows 1..3!)
  // Row 3: cols 0..3 (does not match 0..1 or 2..3, emits both then starts fresh row 3 run!)
  let image = Arc::new(SafeImage::new(Size::new(256, 256)));
  let view = image.as_view();
  {
    let batch = view.dirty_batch();
    for &(tile_x, tile_y) in
      &[(0, 0), (1, 0), (2, 0), (0, 1), (2, 1), (0, 2), (2, 2), (0, 3), (1, 3), (2, 3)]
    {
      view.set_pixel(Point::new(tile_x * DIRTY_TILE_SIZE, tile_y * DIRTY_TILE_SIZE), BLUE, &batch);
    }
  }
  let mut drained = Vec::new();
  image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(
    drained,
    vec![
      Rect::new(Point::new(0, 0), Size::new(192, 64)),
      Rect::new(Point::new(0, 64), Size::new(64, 128)),
      Rect::new(Point::new(128, 64), Size::new(64, 128)),
      Rect::new(Point::new(0, 192), Size::new(192, 64)),
    ]
  );

  // Clean skipped row between identical horizontal spans must not merge across the clean row.
  {
    let batch = view.dirty_batch();
    view.set_pixel(Point::new(0, 0), GREEN, &batch);
    view.set_pixel(Point::new(0, 128), GREEN, &batch);
  }
  drained.clear();
  image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(
    drained,
    vec![
      Rect::new(Point::new(0, 0), Size::new(64, 64)),
      Rect::new(Point::new(0, 128), Size::new(64, 64)),
    ]
  );

  // Row 1 starting strictly right of an un-extended row-0 run must advance past col 0 and still
  // merge col 2 vertically across rows 0..2.
  {
    let batch = view.dirty_batch();
    view.set_pixel(Point::new(0, 0), BLUE, &batch);
    view.set_pixel(Point::new(128, 0), BLUE, &batch);
    view.set_pixel(Point::new(128, 64), BLUE, &batch);
  }
  drained.clear();
  image.drain_dirty_tiles(|tile| drained.push(tile));
  assert_eq!(
    drained,
    vec![
      Rect::new(Point::new(0, 0), Size::new(64, 64)),
      Rect::new(Point::new(128, 0), Size::new(64, 128)),
    ]
  );
}

#[test]
fn append_rect_le_bytes_encodes_full_width_sub_rects_and_multi_chunk_spans() {
  let image = Arc::new(SafeImage::new(Size::new(5, 4)));
  let view = image.as_view();
  {
    let batch = view.dirty_batch();
    for y in 0..4_u8 {
      for x in 0..5_u8 {
        view.set_pixel(
          Point::new(u32::from(x), u32::from(y)),
          Rgb::new(x * 30, y * 50, x + y),
          &batch,
        );
      }
    }
  }
  for rect in [
    Rect::new(Point::new(0, 0), Size::new(5, 4)),
    Rect::new(Point::new(0, 1), Size::new(5, 2)),
    Rect::new(Point::new(0, 1), Size::new(3, 2)),
    Rect::new(Point::new(1, 1), Size::new(3, 2)),
  ] {
    let mut expected = Vec::new();
    for y in rect.origin.y..(rect.origin.y + rect.size.height) {
      for x in rect.origin.x..(rect.origin.x + rect.size.width) {
        let bx = u8::try_from(x).expect("x fits in u8");
        let by = u8::try_from(y).expect("y fits in u8");
        expected.push(Rgb::new(bx * 30, by * 50, bx + by).to_u32().to_le_bytes());
      }
    }
    let mut appended = Vec::new();
    image.append_rect_le_bytes(rect, &mut appended);
    assert_eq!(appended.as_slice(), expected.as_flattened());
  }

  // Exercise multi-kilobyte full-width and strided sub-rect encoding (65 * 32 = 2,080 pixels).
  let large = Arc::new(SafeImage::new(Size::new(65, 32)));
  let large_view = large.as_view();
  {
    let batch = large_view.dirty_batch();
    for y in 0..32_u32 {
      for x in 0..65_u32 {
        large_view.set_pixel(
          Point::new(x, y),
          Rgb::new(u8::try_from(x).unwrap(), u8::try_from(y).unwrap(), 7),
          &batch,
        );
      }
    }
  }
  let mut large_bytes = Vec::new();
  large.append_rect_le_bytes(Rect::new(Point::new(0, 0), Size::new(65, 32)), &mut large_bytes);
  let expected_large: Vec<[u8; 4]> = large.pixels().map(u32::to_le_bytes).collect();
  assert_eq!(large_bytes.as_slice(), expected_large.as_flattened());
}

#[test]
fn dirty_tile_bitmask_fits_in_one_kib_at_8k() {
  // 7680x4320 -> 120 x 68 = 8,160 tiles -> 128 u64 words = 1,024 bytes (1 KiB).
  let tiles_x = 7_680_u32.div_ceil(DIRTY_TILE_SIZE);
  let tiles_y = 4_320_u32.div_ceil(DIRTY_TILE_SIZE);
  let words = ((tiles_x * tiles_y) as usize).div_ceil(u64::BITS as usize);
  assert_eq!(words * size_of::<AtomicU64>(), 1_024);

  // Multi-word bitmask (> 64 tiles): 4160x1 -> 65x1 = 65 tiles -> 2 u64 words = 16 bytes.
  let image = Arc::new(SafeImage::new(Size::new(4_160, 1)));
  assert_eq!(Size::new(image.tiles_x, image.tiles_y), Size::new(65, 1));
  assert_eq!(image.dirty_tiles.len() * size_of::<AtomicU64>(), 16);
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
fn dirty_tile_batch_coalesces_word_updates_flushes_on_word_switch_and_drop() {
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
    assert_eq!(drained, vec![Rect::new(Point::new(0, 0), Size::new(128, 1))]);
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
  assert_eq!(after_rect_drop, vec![Rect::new(Point::new(0, 0), Size::new(128, 1))]);
}

#[test]
fn concurrent_dirty_tile_batching_and_drain_preserve_all_pixels() {
  #[cfg(miri)]
  const HEIGHT: u32 = 2;
  #[cfg(not(miri))]
  const HEIGHT: u32 = 8;

  let size = Size::new(70, HEIGHT);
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
          let index = row + (x as usize);
          mirrored[index] = image.buffer[index].load(Ordering::Relaxed);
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

#[cfg(not(miri))]
proptest! {
  #![proptest_config(ProptestConfig::with_cases(24))]

  #[test]
  fn prop_recursive_splits_are_disjoint_and_publish_exact_dirty_tiles(
    width in 1_u32..=140,
    height in 1_u32..=140,
    target_tiles in 1_usize..=12,
    probe_x in 0_u32..=140,
    probe_y in 0_u32..=140,
  ) {
    let size = Size::new(width, height);
    let image = Arc::new(SafeImage::new(size));
    let mut views = vec![image.as_view()];
    while views.len() < target_tiles {
      let (index, _) =
        views.iter().enumerate().max_by_key(|(_, v)| v.bounds().size.area()).unwrap();
      if views[index].bounds().size.area() <= 1 {
        break;
      }
      let view = views.remove(index);
      let (first, second) = view.split_longest_axis();
      views.push(first);
      views.push(second);
    }

    let total_area: u64 = views.iter().map(|v| v.bounds().size.area()).sum();
    prop_assert_eq!(total_area, size.area());

    let mut touched = vec![0_u8; usize::try_from(size.area()).unwrap()];
    let mut expected_tile_coords = std::collections::BTreeSet::new();
    for view in &views {
      let b = view.bounds();
      for y in b.origin.y..(b.origin.y + b.size.height) {
        for x in b.origin.x..(b.origin.x + b.size.width) {
          let index = (y * width + x) as usize;
          touched[index] += 1;
        }
      }
      let local_x = probe_x % b.size.width;
      let local_y = probe_y % b.size.height;
      let batch = view.dirty_batch();
      view.set_pixel(Point::new(local_x, local_y), RED, &batch);
      expected_tile_coords.insert(((b.origin.x + local_x) / DIRTY_TILE_SIZE, (b.origin.y + local_y) / DIRTY_TILE_SIZE));
    }
    prop_assert!(touched.into_iter().all(|count| count == 1));

    let mut drained = Vec::new();
    image.drain_dirty_tiles(|tile| drained.push(tile));
    let mut actual_coords = std::collections::BTreeSet::new();
    for tile in &drained {
      prop_assert!(tile.origin.x + tile.size.width <= width);
      prop_assert!(tile.origin.y + tile.size.height <= height);
      prop_assert!(tile.size.width > 0);
      prop_assert!(tile.size.height > 0);
      prop_assert_eq!(tile.origin.x % DIRTY_TILE_SIZE, 0);
      prop_assert_eq!(tile.origin.y % DIRTY_TILE_SIZE, 0);
      let tile_start_x = tile.origin.x / DIRTY_TILE_SIZE;
      let tile_end_x = (tile.origin.x + tile.size.width - 1) / DIRTY_TILE_SIZE;
      let tile_start_y = tile.origin.y / DIRTY_TILE_SIZE;
      let tile_end_y = (tile.origin.y + tile.size.height - 1) / DIRTY_TILE_SIZE;
      for tile_y in tile_start_y..=tile_end_y {
        for tile_x in tile_start_x..=tile_end_x {
          prop_assert!(actual_coords.insert((tile_x, tile_y)), "merged dirty rects must be disjoint");
        }
      }
    }
    prop_assert_eq!(actual_coords, expected_tile_coords);

    let mut second_drain = Vec::new();
    image.drain_dirty_tiles(|tile| second_drain.push(tile));
    prop_assert!(second_drain.is_empty());
  }

  #[test]
  fn prop_arbitrary_dirty_tile_masks_merge_into_disjoint_exact_coverage(
    width in 1_u32..=320,
    height in 1_u32..=320,
    mask in any::<u64>(),
  ) {
    let size = Size::new(width, height);
    let image = Arc::new(SafeImage::new(size));
    let tiles_x = width.div_ceil(DIRTY_TILE_SIZE);
    let tiles_y = height.div_ceil(DIRTY_TILE_SIZE);
    let mut expected_coords = std::collections::BTreeSet::new();
    {
      let view = image.as_view();
      let batch = view.dirty_batch();
      for tile_y in 0..tiles_y {
        for tile_x in 0..tiles_x {
          let bit = ((tile_y * tiles_x + tile_x) % 64) as usize;
          if ((mask >> bit) & 1) != 0 {
            view.set_pixel(
              Point::new(tile_x * DIRTY_TILE_SIZE, tile_y * DIRTY_TILE_SIZE),
              RED,
              &batch,
            );
            expected_coords.insert((tile_x, tile_y));
          }
        }
      }
    }

    let mut drained = Vec::new();
    image.drain_dirty_tiles(|tile| drained.push(tile));
    prop_assert!(drained.len() <= expected_coords.len());
    let mut covered_coords = std::collections::BTreeSet::new();
    for rect in &drained {
      prop_assert!(rect.size.width > 0 && rect.size.height > 0);
      prop_assert!(rect.origin.x + rect.size.width <= width);
      prop_assert!(rect.origin.y + rect.size.height <= height);
      prop_assert_eq!(rect.origin.x % DIRTY_TILE_SIZE, 0);
      prop_assert_eq!(rect.origin.y % DIRTY_TILE_SIZE, 0);
      let start_x = rect.origin.x / DIRTY_TILE_SIZE;
      let end_x = (rect.origin.x + rect.size.width - 1) / DIRTY_TILE_SIZE;
      let start_y = rect.origin.y / DIRTY_TILE_SIZE;
      let end_y = (rect.origin.y + rect.size.height - 1) / DIRTY_TILE_SIZE;
      for tile_y in start_y..=end_y {
        for tile_x in start_x..=end_x {
          prop_assert!(covered_coords.insert((tile_x, tile_y)), "merged rects must not overlap");
        }
      }
    }
    prop_assert_eq!(covered_coords, expected_coords);
  }
}
