use std::sync::Arc;

use fractal_core::SafeImage;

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
  let passes = PassMask::try_new((1 << 2) | (1 << 5) | (1 << 6)).unwrap();
  // Pass 2 (step 8, 1x): 2 * 1 = 2 samples; Pass 5 (step 1, 1x): 128; Pass 6 (step 1, 4x): 512.
  assert_eq!(count_grid_remaining_samples::<StubGridState>(size, 2, passes, None), 2 + 128 + 512);

  let partial = StubGridState {
    grid_size: Size::new(16, 8),
    pending: 10,
    active: Rect::new(Point::new(2, 1), Size::new(5, 2)),
  };
  // Pass 6 has 4 samples/pixel (2x2), with no passes after index 6.
  assert_eq!(count_grid_remaining_samples(size, 6, passes, Some(&partial)), 40);
  // Mid-pass on index 5 adds 10 * 1 + 512 from pass 6.
  assert_eq!(count_grid_remaining_samples(size, 5, passes, Some(&partial)), 522);
}

#[test]
fn split_active_grid_crops_final_unit_step_pass_and_handles_coarse_step_alignment() {
  let final_mask = PassMask::try_new(1 << 5).unwrap();
  let image = Arc::new(SafeImage::new(Size::new(20, 12)));
  let state = StubGridState {
    grid_size: Size::new(20, 12),
    pending: 24,
    active: Rect::new(Point::new(4, 6), Size::new(8, 3)),
  };
  let ((left_view, left_state), right_half) =
    split_active_grid(image.as_view(), 5, final_mask, state);
  let right = right_half.unwrap();
  assert_eq!(left_view.bounds(), Rect::new(Point::new(4, 6), Size::new(4, 3)));
  assert_eq!(right.0.bounds(), Rect::new(Point::new(8, 6), Size::new(4, 3)));
  assert_eq!(left_state.unwrap().grid_size(), Size::new(4, 3));
  assert_eq!(right.1.unwrap().grid_size(), Size::new(4, 3));

  // Final-pass active bounds reduced to a single cell become indivisible after cropping.
  let single_cell = StubGridState {
    grid_size: Size::new(20, 12),
    pending: 1,
    active: Rect::new(Point::new(19, 11), Size::new(1, 1)),
  };
  let ((cropped_only, cropped_state), second) =
    split_active_grid(image.as_view(), 5, final_mask, single_cell);
  assert_eq!(cropped_only.bounds(), Rect::new(Point::new(19, 11), Size::new(1, 1)));
  assert_eq!(cropped_state.unwrap().grid_size(), Size::new(1, 1));
  assert!(second.is_none());

  // Coarse pass 2 (`step == 8`): aligned 32x8 vertical split preserves sliced right state.
  let coarse_mask = PassMask::try_new((1 << 2) | (1 << 5)).unwrap();
  let aligned_landscape = Arc::new(SafeImage::new(Size::new(32, 8)));
  let aligned_landscape_state = StubGridState {
    grid_size: Size::new(4, 1),
    pending: 4,
    active: Rect::new(Point::new(0, 0), Size::new(4, 1)),
  };
  let ((_, aligned_left), aligned_right) =
    split_active_grid(aligned_landscape.as_view(), 2, coarse_mask, aligned_landscape_state);
  assert_eq!(aligned_left.unwrap().grid_size(), Size::new(2, 1));
  assert_eq!(aligned_right.unwrap().1.unwrap().grid_size(), Size::new(2, 1));

  // Unaligned 20x8 vertical split (left width 10 % 8 != 0) drops right state so it rebuilds
  // cleanly.
  let odd_landscape = Arc::new(SafeImage::new(Size::new(20, 8)));
  let odd_landscape_state = StubGridState {
    grid_size: Size::new(3, 1),
    pending: 3,
    active: Rect::new(Point::new(0, 0), Size::new(3, 1)),
  };
  let ((_, left_odd), right_odd) =
    split_active_grid(odd_landscape.as_view(), 2, coarse_mask, odd_landscape_state);
  assert_eq!(left_odd.unwrap().grid_size(), Size::new(2, 1));
  assert!(right_odd.unwrap().1.is_none());

  // Portrait 8x20 horizontal split (top height 10 % 8 != 0) drops bottom state; aligned 8x32 keeps
  // it.
  let odd_portrait = Arc::new(SafeImage::new(Size::new(8, 20)));
  let odd_portrait_state = StubGridState {
    grid_size: Size::new(1, 3),
    pending: 3,
    active: Rect::new(Point::new(0, 0), Size::new(1, 3)),
  };
  let ((_, top_odd), bottom_odd) =
    split_active_grid(odd_portrait.as_view(), 2, coarse_mask, odd_portrait_state);
  assert_eq!(top_odd.unwrap().grid_size(), Size::new(1, 2));
  assert!(bottom_odd.unwrap().1.is_none());

  let aligned_portrait = Arc::new(SafeImage::new(Size::new(8, 32)));
  let aligned_portrait_state = StubGridState {
    grid_size: Size::new(1, 4),
    pending: 4,
    active: Rect::new(Point::new(0, 0), Size::new(1, 4)),
  };
  let ((_, top_aligned), bottom_aligned) =
    split_active_grid(aligned_portrait.as_view(), 2, coarse_mask, aligned_portrait_state);
  assert_eq!(top_aligned.unwrap().grid_size(), Size::new(1, 2));
  assert_eq!(bottom_aligned.unwrap().1.unwrap().grid_size(), Size::new(1, 2));
}
