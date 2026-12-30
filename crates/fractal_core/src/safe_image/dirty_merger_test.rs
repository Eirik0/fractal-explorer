#[cfg(not(miri))]
use std::collections::BTreeMap;

#[cfg(not(miri))]
use proptest::prelude::*;

use super::*;

const TILE_SIZE: u32 = 64;

fn rect_step(x: u32, y: u32, width: u32, height: u32, step: u8) -> (Rect<u32>, u8) {
  (Rect::new(Point::new(x, y), Size::new(width, height)), step)
}

fn merge_tiles(image_size: Size<u32>, entries: &[(u32, u32, u8)]) -> Vec<(Rect<u32>, u8)> {
  let mut merger = DirtyRectMerger::new(image_size, TILE_SIZE);
  let mut drained = Vec::new();
  let mut emit = |rect, step| drained.push((rect, step));
  for &(tile_x, tile_y, step) in entries {
    merger.push_tile(tile_x, tile_y, step, &mut emit);
  }
  merger.finish(&mut emit);
  drained
}

#[test]
fn merges_horizontal_and_matching_vertical_runs_without_bridging_gaps() {
  let size = Size::new(256, 256);
  // Row 0: cols 0..3 -> (0, 0, 192, 64)
  // Row 1: cols 0..1 and 2..3 (splits active 0..3 run)
  // Row 2: cols 0..1 and 2..3 (extends both vertically across rows 1..3)
  // Row 3: cols 0..3 (emits both then starts fresh row 3 run)
  let drained = merge_tiles(
    size,
    &[
      (0, 0, 1),
      (1, 0, 1),
      (2, 0, 1),
      (0, 1, 1),
      (2, 1, 1),
      (0, 2, 1),
      (2, 2, 1),
      (0, 3, 1),
      (1, 3, 1),
      (2, 3, 1),
    ],
  );
  assert_eq!(
    drained,
    vec![
      rect_step(0, 0, 192, 64, 1),
      rect_step(0, 64, 64, 128, 1),
      rect_step(128, 64, 64, 128, 1),
      rect_step(0, 192, 192, 64, 1),
    ]
  );

  // Clean skipped row between identical horizontal spans must not merge across the clean row.
  assert_eq!(
    merge_tiles(size, &[(0, 0, 1), (0, 2, 1)]),
    vec![rect_step(0, 0, 64, 64, 1), rect_step(0, 128, 64, 64, 1)]
  );

  // Row 1 starting strictly right of an un-extended row-0 run must advance past col 0 and still
  // merge col 2 vertically across rows 0..2.
  assert_eq!(
    merge_tiles(size, &[(0, 0, 1), (2, 0, 1), (2, 1, 1)]),
    vec![rect_step(0, 0, 64, 64, 1), rect_step(128, 0, 64, 128, 1)]
  );
}

#[test]
fn vertically_adjacent_same_column_runs_with_differing_steps_stay_separate() {
  let size = Size::new(128, 192);
  // Single-column mixed-step stack: (0, 0) at step=16 above (0, 1) at step=64 must not merge,
  // while (0, 2) at step=64 merges vertically with (0, 1).
  assert_eq!(
    merge_tiles(size, &[(0, 0, 16), (0, 1, 64), (0, 2, 64)]),
    vec![rect_step(0, 0, 64, 64, 16), rect_step(0, 64, 64, 128, 64)]
  );

  // Multi-column same-span stack: row 0 (cols 0..2, step=1) above row 1 (cols 0..2, step=16)
  // above row 2 (cols 0..2, step=16) emits row 0 separately and merges rows 1..3.
  assert_eq!(
    merge_tiles(size, &[(0, 0, 1), (1, 0, 1), (0, 1, 16), (1, 1, 16), (0, 2, 16), (1, 2, 16)]),
    vec![rect_step(0, 0, 128, 64, 1), rect_step(0, 64, 128, 128, 16)]
  );
}

#[cfg(not(miri))]
proptest! {
  #![proptest_config(ProptestConfig::with_cases(24))]

  #[test]
  fn prop_arbitrary_dirty_tile_masks_merge_into_disjoint_exact_coverage(
    width in 1_u32..=320,
    height in 1_u32..=320,
    tile_codes in proptest::collection::vec(0_u8..=7, 25),
  ) {
    const STEP_TABLE: [u8; 7] = [1, 2, 4, 8, 16, 32, 64];

    let size = Size::new(width, height);
    let tiles_x = width.div_ceil(TILE_SIZE);
    let tiles_y = height.div_ceil(TILE_SIZE);
    let mut expected_steps = BTreeMap::new();
    let mut inputs = Vec::new();
    for tile_y in 0..tiles_y {
      for tile_x in 0..tiles_x {
        let code = tile_codes[(tile_y * tiles_x + tile_x) as usize];
        if code != 0 {
          let step = STEP_TABLE[usize::from(code - 1)];
          inputs.push((tile_x, tile_y, step));
          expected_steps.insert((tile_x, tile_y), step);
        }
      }
    }

    let drained = merge_tiles(size, &inputs);
    prop_assert!(drained.len() <= expected_steps.len());
    let mut covered_steps = BTreeMap::new();
    for &(rect, step) in &drained {
      prop_assert!(rect.size.width > 0 && rect.size.height > 0);
      prop_assert!(rect.origin.x + rect.size.width <= width);
      prop_assert!(rect.origin.y + rect.size.height <= height);
      prop_assert_eq!(rect.origin.x % TILE_SIZE, 0);
      prop_assert_eq!(rect.origin.y % TILE_SIZE, 0);
      let start_x = rect.origin.x / TILE_SIZE;
      let end_x = (rect.origin.x + rect.size.width - 1) / TILE_SIZE;
      let start_y = rect.origin.y / TILE_SIZE;
      let end_y = (rect.origin.y + rect.size.height - 1) / TILE_SIZE;
      for tile_y in start_y..=end_y {
        for tile_x in start_x..=end_x {
          prop_assert!(
            covered_steps.insert((tile_x, tile_y), step).is_none(),
            "merged rects must not overlap"
          );
        }
      }
    }
    prop_assert_eq!(covered_steps, expected_steps);
  }
}
