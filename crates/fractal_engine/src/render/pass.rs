use fractal_core::{DIRTY_TILE_SIZE, DirtyTileBatch, Point, Rect, Rgb, SafeImageView, Size};

pub const PASS_COUNT: usize = 13;
const ALL_PASS_BITS: u16 = (1 << PASS_COUNT) - 1;
const DEFAULT_PASS_COUNT: usize = 10;
const BASE_STAGE_PASS_COUNT: usize = 7;
const BASE_STAGE_BITS: u16 = (1 << BASE_STAGE_PASS_COUNT) - 1;

pub(super) const PASSES: [RenderPass; PASS_COUNT] = [
  RenderPass { step: 64, samples: 1 },
  RenderPass { step: 32, samples: 1 },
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
  // Strict `<` ensures `1_u16 << PASS_COUNT` cannot overflow in mask shifts.
  assert!(PASS_COUNT < u16::BITS as usize);
  assert!(PASSES[0].step == DIRTY_TILE_SIZE);
  assert!(PASSES[BASE_STAGE_PASS_COUNT - 1].step == 1);
  let mut index = 0;
  while index < PASSES.len() {
    assert!(PASSES[index].step > 0);
    assert!(PASSES[index].samples.is_power_of_two());
    if index < BASE_STAGE_PASS_COUNT {
      assert!(PASSES[index].samples == 1);
      assert!(DIRTY_TILE_SIZE.is_multiple_of(PASSES[index].step));
      assert!(index == 0 || PASSES[index].step < PASSES[index - 1].step);
    } else {
      assert!(PASSES[index].step == 1);
      assert!(PASSES[index].samples > 1);
      assert!(index == BASE_STAGE_PASS_COUNT || PASSES[index].samples > PASSES[index - 1].samples);
    }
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

  pub(super) const fn starts_with_coarse_pass(self) -> bool {
    PASSES[self.first_pass()].step > 1
  }

  /// Returns `true` when pass `0` (`1/4096`, `step == DIRTY_TILE_SIZE`) is enabled, guaranteeing
  /// every `64x64` tile is completely overwritten before publication so pixel zeroing can be
  /// skipped on buffer reuse.
  pub(super) const fn includes_full_tile_coarse(self) -> bool {
    (self.bits & 1) != 0
  }

  /// Returns the initial scheduling stage: single-sample passes (`1/4096..1x`) when any are
  /// enabled, otherwise the entire supersampling mask (`4x..4096x`).
  pub(super) const fn first_stage(self) -> Self {
    let base = self.bits & BASE_STAGE_BITS;
    if base != 0 { Self { bits: base } } else { self }
  }

  /// Returns the remaining supersampling stage (`4x..4096x`) after `finished` completes, if any.
  pub(super) const fn next_stage(self, finished: Self) -> Option<Self> {
    let remaining = self.bits & !((1_u16 << (finished.last_pass() + 1)) - 1);
    if remaining == 0 { None } else { Some(Self { bits: remaining }) }
  }

  pub(super) const fn first_pass(self) -> usize {
    self.bits.trailing_zeros() as usize
  }

  pub(super) const fn last_pass(self) -> usize {
    (u16::BITS - 1 - self.bits.leading_zeros()) as usize
  }

  pub(super) const fn next_pass(self, current: usize) -> Option<usize> {
    assert!(current < PASS_COUNT, "pass index out of bounds");
    let remaining = self.bits & !((1_u16 << (current + 1)) - 1);
    if remaining == 0 { None } else { Some(remaining.trailing_zeros() as usize) }
  }

  pub(super) const fn iter_from(self, start: usize) -> PassIter {
    assert!(start < PASS_COUNT, "pass index out of bounds");
    PassIter { remaining: self.bits & !((1_u16 << start) - 1) }
  }

  pub(super) const fn iter_after(self, current: usize) -> PassIter {
    assert!(current < PASS_COUNT, "pass index out of bounds");
    PassIter { remaining: self.bits & !((1_u16 << (current + 1)) - 1) }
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
  pub(super) fn total_samples(self, size: Size<u32>) -> u64 {
    self.grid_size(size).area() * self.samples_per_pixel()
  }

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
#[path = "pass_test.rs"]
mod tests;
