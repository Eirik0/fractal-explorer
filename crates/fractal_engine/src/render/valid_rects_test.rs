use fractal_core::{DIRTY_TILE_SIZE, Point, Rect, Size};
use proptest::prelude::*;

use super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;

#[test]
fn cropped_regions_partitions_outer_minus_inner_without_overlap() {
  let outer = Rect::new(Point::new(4, 6), Size::new(10, 8));
  assert_eq!(cropped_regions(outer, outer), [None, None, None, None]);

  let inner = Rect::new(Point::new(6, 9), Size::new(5, 3));
  let strips: Vec<Rect<u32>> = cropped_regions(outer, inner).into_iter().flatten().collect();
  assert_eq!(
    strips,
    vec![
      Rect::new(Point::new(4, 6), Size::new(10, 3)),
      Rect::new(Point::new(4, 12), Size::new(10, 2)),
      Rect::new(Point::new(4, 9), Size::new(2, 3)),
      Rect::new(Point::new(11, 9), Size::new(3, 3)),
    ]
  );

  let mut coverage = vec![0_u8; usize::try_from(outer.size.area()).unwrap()];
  for rect in strips.into_iter().chain(std::iter::once(inner)) {
    for y in rect.origin.y..(rect.origin.y + rect.size.height) {
      for x in rect.origin.x..(rect.origin.x + rect.size.width) {
        let index = ((y - outer.origin.y) * outer.size.width + (x - outer.origin.x)) as usize;
        coverage[index] += 1;
      }
    }
  }
  assert!(coverage.into_iter().all(|count| count == 1));
}

#[test]
fn valid_rects_shifts_clips_and_groups_uniform_stages_preserving_tier_barrier() {
  let viewport = Size::new(200, 120);
  let mut valid = ValidRects::empty();
  let passes = PassMask::DEFAULT;

  // Empty valid rects start with Stage 1 (1/4096..1x) covering the full viewport.
  let stage1 = valid.next_stage(passes, viewport).expect("stage 1");
  assert_eq!(stage1.stage, passes.first_stage());
  assert_eq!(stage1.valid_rect, None);

  // Completing Stage 1 advances to Stage 2 (4x..64x) over full viewport.
  valid.record_stage_completed(stage1.stage, viewport);
  let stage2 = valid.next_stage(passes, viewport).expect("stage 2");
  assert_eq!(stage2.stage.bits(), (1 << 7) | (1 << 8) | (1 << 9));
  assert_eq!(stage2.valid_rect, None);

  // Completing Stage 2 settles all enabled passes.
  valid.record_stage_completed(stage2.stage, viewport);
  assert_eq!(valid.next_stage(passes, viewport), None);

  // Pan (+20, -10) shifts all settled passes to [20..200) x [0..110), scheduling Stage 1 on the
  // exposed L-strip first while preserving Stage 2's valid_rect.
  let union = valid.shift(20, -10, viewport).expect("preserved overlap");
  let shifted = Rect::new(Point::new(20, 0), Size::new(180, 110));
  assert_eq!(union, shifted);
  let pan_stage1 = valid.next_stage(passes, viewport).expect("pan stage 1");
  assert_eq!(pan_stage1.stage, passes.first_stage());
  assert_eq!(pan_stage1.valid_rect, Some(shifted));

  // Restoring to published mask `0b11` (passes 0..2 published) promotes passes 0..2 to full
  // viewport while reverting unpublished passes back to `baseline`; a second pan (+15, 0) yields
  // distinct stages for [0..2] vs [2..7] vs [7..10].
  let baseline = valid;
  valid.restore_to_published(&baseline, 0b11, viewport);
  let union2 = valid.shift(15, 0, viewport).expect("second pan overlap");
  assert_eq!(union2, Rect::new(Point::new(15, 0), Size::new(185, 120)));

  let stage_a = valid.next_stage(passes, viewport).expect("stage A");
  assert_eq!(stage_a.stage, union_masks(pass_mask(64, 1), pass_mask(32, 1)));
  assert_eq!(stage_a.valid_rect, Some(Rect::new(Point::new(15, 0), Size::new(185, 120))));
  valid.record_stage_completed(stage_a.stage, viewport);

  let stage_b = valid.next_stage(passes, viewport).expect("stage B");
  assert_eq!(stage_b.stage.first_pass(), 2);
  assert_eq!(stage_b.stage.last_pass(), 6);
  assert_eq!(stage_b.valid_rect, Some(Rect::new(Point::new(35, 0), Size::new(165, 110))));
  valid.record_stage_completed(stage_b.stage, viewport);

  let stage_c = valid.next_stage(passes, viewport).expect("stage C");
  assert_eq!(stage_c.stage, stage2.stage);
  assert_eq!(stage_c.valid_rect, Some(Rect::new(Point::new(35, 0), Size::new(165, 110))));

  // Shifting an interior rect verifies `y1 - y0` union height and unclamped `x1`/`y1` shifts.
  let mut offset_valid = ValidRects::empty();
  offset_valid.record_stage_completed(pass_mask(64, 1), viewport);
  assert_eq!(
    offset_valid.shift(-15, -20, viewport),
    Some(Rect::new(Point::new(0, 0), Size::new(185, 100)))
  );
  assert_eq!(
    offset_valid.shift(5, 7, viewport),
    Some(Rect::new(Point::new(5, 7), Size::new(185, 100)))
  );
  offset_valid.clear();
  assert_eq!(offset_valid.union_bounds(), None);

  // Shifting beyond viewport bounds clears all preserved rects.
  assert_eq!(valid.shift(200, 0, viewport), None);
}

#[test]
fn decompose_exposed_regions_aligns_nonzero_tile_left_origin_and_exact_integer_pan_validates_bounds()
 {
  // Origin `(70, 70)` crosses tile `(1, 1)` (`left_aligned = 64`, `top_aligned = 64`), separating
  // 64-aligned bulk strips from the `6 px` boundary fringes along both axes.
  let exposed = decompose_exposed_regions(
    Size::new(200, 160),
    Some(Rect::new(Point::new(70, 70), Size::new(130, 90))),
  );
  assert_eq!(
    exposed,
    vec![
      Rect::new(Point::new(0, 0), Size::new(200, 64)),
      Rect::new(Point::new(0, 64), Size::new(64, 96)),
      Rect::new(Point::new(64, 64), Size::new(136, 6)),
      Rect::new(Point::new(64, 70), Size::new(6, 90)),
    ]
  );

  let pan =
    |dx: f64, dy: f64| ViewTransform { offset: Point::new(dx, dy), ..ViewTransform::default() };
  assert_eq!(exact_integer_pan(pan(12.0, -5.0)), Some((12, -5)));
  assert_eq!(
    exact_integer_pan(pan(f64::from(i32::MIN), f64::from(i32::MAX))),
    Some((i32::MIN, i32::MAX))
  );
  assert_eq!(
    exact_integer_pan(pan(f64::from(i32::MAX), f64::from(i32::MIN))),
    Some((i32::MAX, i32::MIN))
  );

  for invalid in [
    ViewTransform { offset: Point::new(4.0, 0.0), log_scale: 0.25, ..ViewTransform::default() },
    ViewTransform { offset: Point::new(4.0, 0.0), delta_rotation: 0.1, ..ViewTransform::default() },
    pan(f64::NAN, 0.0),
    pan(0.0, f64::INFINITY),
    pan(1.5, 0.0),
    pan(0.0, -2.5),
    pan(f64::from(i32::MIN) - 1.0, 0.0),
    pan(f64::from(i32::MAX) + 1.0, 0.0),
    pan(0.0, f64::from(i32::MIN) - 1.0),
    pan(0.0, f64::from(i32::MAX) + 1.0),
  ] {
    assert_eq!(exact_integer_pan(invalid), None);
  }
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_decompose_exposed_regions_forms_exact_disjoint_partition_with_aligned_bulk(
    width in 1_u32..=320,
    height in 1_u32..=260,
    vx_ratio in 0_u32..=100,
    vy_ratio in 0_u32..=100,
    vw_ratio in 1_u32..=100,
    vh_ratio in 1_u32..=100,
  ) {
    let viewport = Size::new(width, height);
    let vx = (vx_ratio * (width - 1)) / 100;
    let vy = (vy_ratio * (height - 1)) / 100;
    let max_w = width - vx;
    let max_h = height - vy;
    let vw = ((vw_ratio * max_w) / 100).max(1).min(max_w);
    let vh = ((vh_ratio * max_h) / 100).max(1).min(max_h);
    let valid = Rect::new(Point::new(vx, vy), Size::new(vw, vh));

    let exposed = decompose_exposed_regions(viewport, Some(valid));
    let mut coverage = vec![0_u8; usize::try_from(viewport.area()).unwrap()];

    for rect in exposed.iter().copied().chain(std::iter::once(valid)) {
      prop_assert!(rect.size.width > 0 && rect.size.height > 0);
      prop_assert!(rect.origin.x + rect.size.width <= width);
      prop_assert!(rect.origin.y + rect.size.height <= height);
      for y in rect.origin.y..(rect.origin.y + rect.size.height) {
        for x in rect.origin.x..(rect.origin.x + rect.size.width) {
          let index = (y * width + x) as usize;
          coverage[index] += 1;
        }
      }
    }
    prop_assert!(coverage.into_iter().all(|count| count == 1));

    // Every exposed rectangle strictly outside valid's enclosing 64x64 box must be 64-aligned.
    let left_aligned = (vx / DIRTY_TILE_SIZE) * DIRTY_TILE_SIZE;
    let top_aligned = (vy / DIRTY_TILE_SIZE) * DIRTY_TILE_SIZE;
    let right_aligned = (vx + vw).next_multiple_of(DIRTY_TILE_SIZE).min(width);
    let bottom_aligned = (vy + vh).next_multiple_of(DIRTY_TILE_SIZE).min(height);
    for rect in exposed {
      let inside_box = rect.origin.x >= left_aligned
        && rect.origin.y >= top_aligned
        && rect.origin.x + rect.size.width <= right_aligned
        && rect.origin.y + rect.size.height <= bottom_aligned;
      if !inside_box {
        prop_assert!(rect.origin.x.is_multiple_of(DIRTY_TILE_SIZE));
        prop_assert!(rect.origin.y.is_multiple_of(DIRTY_TILE_SIZE));
      }
    }
  }
}
