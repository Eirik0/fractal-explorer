use proptest::prelude::*;

use super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;

#[test]
fn samples_remaining() {
  assert_eq!(
    RenderPass { step: 10, samples: 1 }.samples_remaining(Point::new(0, 0), Size::new(100, 100)),
    100
  );
  assert_eq!(
    RenderPass { step: 3, samples: 1 }.samples_remaining(Point::new(0, 0), Size::new(10, 10)),
    16
  );
  assert_eq!(
    RenderPass { step: 1, samples: 1 }.samples_remaining(Point::new(0, 0), Size::new(100, 100)),
    10_000
  );
  assert_eq!(
    RenderPass { step: 1, samples: 2 }.samples_remaining(Point::new(0, 0), Size::new(100, 100)),
    40_000
  );
  assert_eq!(
    RenderPass { step: 1, samples: 64 }.samples_remaining(Point::new(0, 0), Size::new(3840, 2160)),
    33_973_862_400
  );
}

#[test]
fn samples_remaining_with_start_and_completed_bounds() {
  let pass = RenderPass { step: 2, samples: 1 };
  let size = Size::new(10, 10);
  assert_eq!(pass.samples_remaining(Point::new(0, 0), size), 25);
  assert_eq!(pass.samples_remaining(Point::new(0, 2), size), 20);
  assert_eq!(pass.samples_remaining(Point::new(2, 0), size), 24);
  assert_eq!(pass.samples_remaining(Point::new(1, 0), size), 25);
  assert_eq!(pass.samples_remaining(Point::new(9, 8), size), 1);
  assert_eq!(pass.samples_remaining(Point::new(8, 8), size), 1);
  assert_eq!(pass.samples_remaining(Point::new(0, 10), size), 0);
}

#[test]
fn all_passes_samples_remaining_matches_visited_loop_steps() {
  for pass in PASSES {
    let step = usize::try_from(pass.step).expect("step fits in usize");
    for size in [Size::new(17, 13), Size::new(65, 3)] {
      for start in [Point::new(0, 0), Point::new(4, 2), Point::new(16, 5)] {
        let mut visited_pixels = 0_u64;
        for y in (start.y..size.height).step_by(step) {
          let start_x = if y == start.y { start.x } else { 0 };
          for _ in (start_x..size.width).step_by(step) {
            visited_pixels += 1;
          }
        }
        assert_eq!(pass.samples_remaining(start, size), visited_pixels * pass.samples_per_pixel());
      }
    }
  }
}

#[test]
fn pass_mask_navigation_and_iteration() {
  assert_eq!(PassMask::DEFAULT.first_pass(), 0);
  assert_eq!(PassMask::DEFAULT.last_pass(), 9);
  assert_eq!(PassMask::DEFAULT.bits(), 0b0011_1111_1111);
  assert_eq!(PASSES[PassMask::DEFAULT.last_pass()], RenderPass { step: 1, samples: 8 });
  assert_eq!(PASSES[1], RenderPass { step: 32, samples: 1 });

  let sparse = PassMask::try_new((1 << 3) | (1 << 6) | (1 << 12)).unwrap();
  assert_eq!(sparse.first_pass(), 3);
  assert_eq!(sparse.last_pass(), 12);
  assert_eq!(sparse.next_pass(3), Some(6));
  assert_eq!(sparse.next_pass(6), Some(12));
  assert_eq!(sparse.next_pass(12), None);
  assert_eq!(sparse.iter_from(3).map(|(index, _)| index).collect::<Vec<_>>(), vec![3, 6, 12]);
  assert_eq!(sparse.iter_after(3).map(|(index, _)| index).collect::<Vec<_>>(), vec![6, 12]);
  assert_eq!(sparse.iter_after(12).count(), 0);
  assert_eq!(PASSES[3], RenderPass { step: 8, samples: 1 });
  assert_eq!(PASSES[11], RenderPass { step: 1, samples: 32 });
  assert_eq!(PASSES[12], RenderPass { step: 1, samples: 64 });
}

#[test]
fn pass_mask_test_helpers_match_configured_passes() {
  for (index, pass) in PASSES.iter().enumerate() {
    let expected = PassMask::try_new(1_u16 << index).unwrap();
    assert_eq!(pass_mask(pass.step, pass.samples), expected);
  }

  let p32 = pass_mask(32, 1);
  let p1x = pass_mask(1, 1);
  assert_eq!(union_masks(p32, p32), p32);
  assert_eq!(union_masks(p32, p1x).bits(), (1 << 1) | (1 << 6));
}

#[test]
fn pass_mask_try_new_bounds() {
  assert_eq!(PassMask::try_new(0), None);
  assert_eq!(PassMask::try_new(1 << PASS_COUNT), None);
  assert_eq!(PassMask::try_new(ALL_PASS_BITS | (1 << PASS_COUNT)), None);
  assert_eq!(PassMask::try_new(1).map(PassMask::bits), Some(1));
  assert_eq!(PassMask::try_new(ALL_PASS_BITS).map(PassMask::bits), Some(ALL_PASS_BITS));
}

#[test]
fn pass_mask_two_tier_stage_decomposition() {
  assert!(PassMask::DEFAULT.includes_full_tile_coarse());
  assert!(pass_mask(64, 1).includes_full_tile_coarse());
  assert!(!pass_mask(32, 1).includes_full_tile_coarse());
  assert!(!pass_mask(1, 1).includes_full_tile_coarse());

  let stage1 = PassMask::DEFAULT.first_stage();
  assert_eq!(stage1.bits(), BASE_STAGE_BITS);
  let stage2 = PassMask::DEFAULT.next_stage(stage1).expect("AA stage follows base stage");
  assert_eq!(stage2.bits(), (1 << 7) | (1 << 8) | (1 << 9));
  assert_eq!(PassMask::DEFAULT.next_stage(stage2), None);

  let base_only = union_masks(pass_mask(2, 1), pass_mask(1, 1));
  assert_eq!(base_only.first_stage(), base_only);
  assert_eq!(base_only.next_stage(base_only), None);

  let aa_only = union_masks(pass_mask(1, 2), pass_mask(1, 64));
  assert_eq!(aa_only.first_stage(), aa_only);
  assert_eq!(aa_only.next_stage(aa_only), None);

  let coarse_plus_aa = union_masks(pass_mask(4, 1), pass_mask(1, 4));
  let coarse_stage = coarse_plus_aa.first_stage();
  assert_eq!(coarse_stage, pass_mask(4, 1));
  let aa_stage = coarse_plus_aa.next_stage(coarse_stage).expect("AA stage follows coarse stage");
  assert_eq!(aa_stage, pass_mask(1, 4));
  assert_eq!(coarse_plus_aa.next_stage(aa_stage), None);
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_samples_remaining_matches_exact_loop_step_count(
    pass_index in 0_usize..PASS_COUNT,
    width in 1_u32..=96,
    height in 1_u32..=96,
    start_x in 0_u32..=100,
    start_y in 0_u32..=100,
  ) {
    let pass = PASSES[pass_index];
    let step = usize::try_from(pass.step).unwrap();
    let size = Size::new(width, height);
    let start = Point::new(start_x, start_y);
    let mut visited = 0_u64;
    for y in (start.y..size.height).step_by(step) {
      let row_start = if y == start.y { start.x } else { 0 };
      for _ in (row_start..size.width).step_by(step) {
        visited += 1;
      }
    }
    prop_assert_eq!(pass.samples_remaining(start, size), visited * pass.samples_per_pixel());
  }

  #[test]
  fn prop_pass_mask_try_new_accepts_non_zero_subset_of_all_pass_bits_only(bits in any::<u16>()) {
    let valid = bits != 0 && (bits & !ALL_PASS_BITS) == 0;
    let parsed = PassMask::try_new(bits);
    prop_assert_eq!(parsed.is_some(), valid);
    if let Some(mask) = parsed {
      prop_assert_eq!(mask.bits(), bits);
      let indices: Vec<usize> = mask.iter_from(mask.first_pass()).map(|(index, _)| index).collect();
      prop_assert_eq!(*indices.first().unwrap(), mask.first_pass());
      prop_assert_eq!(*indices.last().unwrap(), mask.last_pass());
      prop_assert!(indices.windows(2).all(|w| w[0] < w[1]));
    }
  }
}
