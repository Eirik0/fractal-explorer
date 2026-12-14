use fractal_core::{DirtyTileBatch, Point, Rect, Rgb, SafeImageView, Size};

const NUM_PASSES: usize = 12;
const ALL_PASS_BITS: u16 = (1 << NUM_PASSES) - 1;
const DEFAULT_PASS_COUNT: usize = 9;

pub(super) const PASSES: [RenderPass; NUM_PASSES] = [
  RenderPass { step: 64, samples: 1 },
  RenderPass { step: 16, samples: 1 },
  RenderPass { step: 8, samples: 1 },
  RenderPass { step: 4, samples: 1 },
  RenderPass { step: 2, samples: 1 },
  RenderPass { step: 1, samples: 1 },
  RenderPass { step: 1, samples: 2 },
  RenderPass { step: 1, samples: 4 },
  RenderPass { step: 1, samples: 8 },
  RenderPass { step: 1, samples: 16 },
  RenderPass { step: 1, samples: 32 },
  RenderPass { step: 1, samples: 64 },
];

const _: () = {
  // Strict `<` ensures `1_u16 << NUM_PASSES` cannot overflow in mask shifts.
  assert!(NUM_PASSES < u16::BITS as usize);
  let mut index = 0;
  while index < PASSES.len() {
    assert!(PASSES[index].step > 0);
    assert!(PASSES[index].samples.is_power_of_two());
    index += 1;
  }
};

/// Non-empty bitmask selecting which progressive render passes are executed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PassMask {
  bits: u16,
}

impl PassMask {
  /// Default passes: `1/4096` through `64x` (`256x`, `1024x`, and `4096x` are opt-in).
  pub const DEFAULT: Self = Self { bits: (1 << DEFAULT_PASS_COUNT) - 1 };

  #[must_use]
  pub const fn try_new(bits: u16) -> Option<Self> {
    if bits == 0 || (bits & !ALL_PASS_BITS) != 0 {
      return None;
    }
    Some(Self { bits })
  }

  #[must_use]
  pub const fn bits(self) -> u16 {
    self.bits
  }

  pub(super) const fn first_pass(self) -> usize {
    self.bits.trailing_zeros() as usize
  }

  pub(super) const fn last_pass(self) -> usize {
    (u16::BITS - 1 - self.bits.leading_zeros()) as usize
  }

  pub(super) const fn next_pass(self, current: usize) -> Option<usize> {
    assert!(current < NUM_PASSES, "pass index out of bounds");
    let remaining = self.bits & !((1_u16 << (current + 1)) - 1);
    if remaining == 0 { None } else { Some(remaining.trailing_zeros() as usize) }
  }

  pub(super) const fn iter_from(self, start: usize) -> PassIter {
    assert!(start < NUM_PASSES, "pass index out of bounds");
    PassIter { remaining: self.bits & !((1_u16 << start) - 1) }
  }

  pub(super) const fn iter_after(self, current: usize) -> PassIter {
    assert!(current < NUM_PASSES, "pass index out of bounds");
    PassIter { remaining: self.bits & !((1_u16 << (current + 1)) - 1) }
  }

  #[cfg(test)]
  #[must_use]
  pub(super) const fn new(bits: u16) -> Self {
    Self::try_new(bits).expect("pass mask must select at least one valid pass")
  }
}

#[derive(Clone, Debug)]
pub(super) struct PassIter {
  remaining: u16,
}

impl Iterator for PassIter {
  type Item = (usize, RenderPass);

  fn next(&mut self) -> Option<Self::Item> {
    if self.remaining == 0 {
      return None;
    }
    let index = self.remaining.trailing_zeros() as usize;
    self.remaining &= self.remaining - 1;
    Some((index, PASSES[index]))
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RenderPass {
  pub(super) step: u32,
  pub(super) samples: u32,
}

impl RenderPass {
  pub(super) const fn grid_size(self, size: Size<u32>) -> Size<u32> {
    Size::new(size.width.div_ceil(self.step), size.height.div_ceil(self.step))
  }

  pub(super) fn samples_remaining(self, start: Point<u32>, size: Size<u32>) -> u64 {
    if start.y >= size.height {
      return 0;
    }
    let rows = (size.height - start.y).div_ceil(self.step);
    let full_row_pixels = size.width.div_ceil(self.step);
    let first_row_pixels = size.width.saturating_sub(start.x).div_ceil(self.step);

    (u64::from(first_row_pixels) + u64::from(rows - 1) * u64::from(full_row_pixels))
      * self.samples_per_pixel()
  }

  pub(super) fn samples_per_pixel(self) -> u64 {
    u64::from(self.samples) * u64::from(self.samples)
  }

  #[inline]
  pub(super) fn draw_pixel(
    self,
    image: &SafeImageView,
    view_pixel: Point<u32>,
    color: Rgb,
    dirty_batch: &DirtyTileBatch<'_>,
  ) {
    if self.step > 1 {
      image.fill_rect(Rect::new(view_pixel, Size::new(self.step, self.step)), color, dirty_batch);
    } else {
      image.set_pixel(view_pixel, color, dirty_batch);
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_samples_remaining() {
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
      RenderPass { step: 1, samples: 64 }
        .samples_remaining(Point::new(0, 0), Size::new(3840, 2160)),
      33_973_862_400
    );
  }

  #[test]
  fn test_samples_remaining_with_start_and_completed_bounds() {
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
  fn test_all_passes_samples_remaining_matches_visited_loop_steps() {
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
          assert_eq!(
            pass.samples_remaining(start, size),
            visited_pixels * pass.samples_per_pixel()
          );
        }
      }
    }
  }

  #[test]
  fn test_pass_mask_navigation_and_iteration() {
    assert_eq!(PassMask::DEFAULT.first_pass(), 0);
    assert_eq!(PassMask::DEFAULT.last_pass(), 8);
    assert_eq!(PassMask::DEFAULT.bits(), 0b001_1111_1111);
    assert_eq!(PASSES[PassMask::DEFAULT.last_pass()], RenderPass { step: 1, samples: 8 });

    let sparse = PassMask::new((1 << 2) | (1 << 5) | (1 << 11));
    assert_eq!(sparse.first_pass(), 2);
    assert_eq!(sparse.last_pass(), 11);
    assert_eq!(sparse.next_pass(2), Some(5));
    assert_eq!(sparse.next_pass(5), Some(11));
    assert_eq!(sparse.next_pass(11), None);
    assert_eq!(sparse.iter_from(2).map(|(index, _)| index).collect::<Vec<_>>(), vec![2, 5, 11]);
    assert_eq!(sparse.iter_after(2).map(|(index, _)| index).collect::<Vec<_>>(), vec![5, 11]);
    assert_eq!(sparse.iter_after(11).count(), 0);
    assert_eq!(PASSES[2], RenderPass { step: 8, samples: 1 });
    assert_eq!(PASSES[10], RenderPass { step: 1, samples: 32 });
    assert_eq!(PASSES[11], RenderPass { step: 1, samples: 64 });
  }

  #[test]
  fn test_pass_mask_try_new_bounds() {
    assert_eq!(PassMask::try_new(0), None);
    assert_eq!(PassMask::try_new(1 << NUM_PASSES), None);
    assert_eq!(PassMask::try_new(ALL_PASS_BITS | (1 << NUM_PASSES)), None);
    assert_eq!(PassMask::try_new(1), Some(PassMask::new(1)));
    assert_eq!(PassMask::try_new(ALL_PASS_BITS), Some(PassMask::new(ALL_PASS_BITS)));
  }
}
