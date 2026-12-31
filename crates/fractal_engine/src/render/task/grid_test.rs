use std::sync::Arc;

use fractal_core::SafeImage;

use super::super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
struct StubGridState {
  grid_size: Size<u32>,
  pending: u64,
  active: Rect<u32>,
}

impl GridState for StubGridState {
  fn grid_size(&self) -> Size<u32> {
    self.grid_size
  }

  fn pending_cells(&self) -> u64 {
    self.pending
  }

  fn active_bounds(&self) -> Rect<u32> {
    self.active
  }

  fn slice(&self, sub_rect: Rect<u32>) -> Self {
    Self {
      grid_size: sub_rect.size,
      pending: sub_rect.size.area(),
      active: Rect::new(Point::new(0, 0), sub_rect.size),
    }
  }
}

#[test]
fn count_grid_remaining_samples_combines_active_state_and_later_passes() {
  let size = Size::new(16, 8);
  let pass_step8 = pass_mask(8, 1);
  let pass_1x = pass_mask(1, 1);
  let pass_4x = pass_mask(1, 2);
  let p8 = pass_step8.first_pass();
  let p1x = pass_1x.first_pass();
  let p4x = pass_4x.first_pass();
  let passes = union_masks(union_masks(pass_step8, pass_1x), pass_4x);
  // step 8 (1x): 2 * 1 = 2 samples; 1x: 128; 4x: 512.
  assert_eq!(count_grid_remaining_samples::<StubGridState>(size, p8, passes, None), 2 + 128 + 512);

  let partial = StubGridState {
    grid_size: Size::new(16, 8),
    pending: 10,
    active: Rect::new(Point::new(2, 1), Size::new(5, 2)),
  };
  // 4x has 4 samples/pixel (2x2), with no passes after it.
  assert_eq!(count_grid_remaining_samples(size, p4x, passes, Some(&partial)), 40);
  // Mid-pass on 1x adds 10 * 1 + 512 from 4x.
  assert_eq!(count_grid_remaining_samples(size, p1x, passes, Some(&partial)), 522);
}

#[test]
fn split_active_grid_crops_final_unit_step_pass_and_handles_coarse_step_alignment() {
  let final_mask = pass_mask(1, 1);
  let p1x = final_mask.first_pass();
  let image = Arc::new(SafeImage::new(Size::new(20, 12)));
  let state = StubGridState {
    grid_size: Size::new(20, 12),
    pending: 24,
    active: Rect::new(Point::new(4, 6), Size::new(8, 3)),
  };
  let ((left_view, left_state), right_half) =
    split_active_grid(image.as_view(), p1x, final_mask, state);
  let right = right_half.unwrap();
  assert_eq!(left_view.bounds(), Rect::new(Point::new(4, 6), Size::new(4, 3)));
  assert_eq!(right.0.bounds(), Rect::new(Point::new(8, 6), Size::new(4, 3)));
  assert_eq!(left_state.grid_size(), Size::new(4, 3));
  assert_eq!(right.1.grid_size(), Size::new(4, 3));

  // Final-pass active bounds reduced to a single cell become indivisible after cropping.
  let single_cell = StubGridState {
    grid_size: Size::new(20, 12),
    pending: 1,
    active: Rect::new(Point::new(19, 11), Size::new(1, 1)),
  };
  let ((cropped_only, cropped_state), second) =
    split_active_grid(image.as_view(), p1x, final_mask, single_cell);
  assert_eq!(cropped_only.bounds(), Rect::new(Point::new(19, 11), Size::new(1, 1)));
  assert_eq!(cropped_state.grid_size(), Size::new(1, 1));
  assert!(second.is_none());

  // Coarse pass `step == 8`: tile-aligned vertical and horizontal splits always divide cleanly by
  // `step` and preserve both sliced grid halves without discarding work.
  let pass_step8 = pass_mask(8, 1);
  let p8 = pass_step8.first_pass();
  let coarse_mask = union_masks(pass_step8, final_mask);
  let aligned_landscape = Arc::new(SafeImage::new(Size::new(130, 64)));
  let aligned_landscape_state = StubGridState {
    grid_size: Size::new(17, 8),
    pending: 136,
    active: Rect::new(Point::new(0, 0), Size::new(17, 8)),
  };
  let ((left_view, aligned_left), aligned_right) =
    split_active_grid(aligned_landscape.as_view(), p8, coarse_mask, aligned_landscape_state);
  let (right_view, right_state) = aligned_right.unwrap();
  assert_eq!(left_view.bounds(), Rect::new(Point::new(0, 0), Size::new(64, 64)));
  assert_eq!(right_view.bounds(), Rect::new(Point::new(64, 0), Size::new(66, 64)));
  assert_eq!(aligned_left.grid_size(), Size::new(8, 8));
  assert_eq!(right_state.grid_size(), Size::new(9, 8));

  let aligned_portrait = Arc::new(SafeImage::new(Size::new(64, 130)));
  let aligned_portrait_state = StubGridState {
    grid_size: Size::new(8, 17),
    pending: 136,
    active: Rect::new(Point::new(0, 0), Size::new(8, 17)),
  };
  let ((top_view, top_aligned), bottom_aligned) =
    split_active_grid(aligned_portrait.as_view(), p8, coarse_mask, aligned_portrait_state);
  let (bottom_view, bottom_state) = bottom_aligned.unwrap();
  assert_eq!(top_view.bounds(), Rect::new(Point::new(0, 0), Size::new(64, 64)));
  assert_eq!(bottom_view.bounds(), Rect::new(Point::new(0, 64), Size::new(64, 66)));
  assert_eq!(top_aligned.grid_size(), Size::new(8, 8));
  assert_eq!(bottom_state.grid_size(), Size::new(8, 9));

  // Regions within a single 64x64 tile remain indivisible while `step > 1`.
  let single_tile = Arc::new(SafeImage::new(Size::new(64, 64)));
  let single_tile_state = StubGridState {
    grid_size: Size::new(8, 8),
    pending: 64,
    active: Rect::new(Point::new(0, 0), Size::new(8, 8)),
  };
  let ((kept_view, kept_state), none_half) =
    split_active_grid(single_tile.as_view(), p8, coarse_mask, single_tile_state);
  assert_eq!(kept_view.bounds(), Rect::new(Point::new(0, 0), Size::new(64, 64)));
  assert_eq!(kept_state.grid_size(), Size::new(8, 8));
  assert!(none_half.is_none());
}
