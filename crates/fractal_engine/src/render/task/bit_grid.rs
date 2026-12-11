use fractal_core::{Point, Rect, Size};

const CELLS_PER_WORD: usize = 32;
// Bit 1 of each 2-bit cell is `1` for evaluated states (`Escaped`, `Trapped`) and `0` for pending
// states.
const EVALUATED_HIGH_BITS: u64 = 0xAAAA_AAAA_AAAA_AAAA;
const REPEAT_2BIT_MULTIPLIER: u64 = 0x5555_5555_5555_5555;

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CellState {
  Unvisited = 0b00,
  Enqueued = 0b01,
  Escaped = 0b10,
  Trapped = 0b11,
}

impl CellState {
  #[inline]
  const fn from_bits(bits: u8) -> Self {
    match bits & 0b11 {
      0b00 => Self::Unvisited,
      0b01 => Self::Enqueued,
      0b10 => Self::Escaped,
      _ => Self::Trapped,
    }
  }
}

/// Compact 2-bit-per-cell 2D grid (`32` cells per `u64` word) supporting `u32` flat cell indices.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PackedCellGrid {
  size: Size<u32>,
  len: usize,
  words: Box<[u64]>,
}

impl PackedCellGrid {
  pub(super) fn new(size: Size<u32>) -> Self {
    assert!(size.width > 0 && size.height > 0, "grid dimensions must be non-zero");
    let area = size.area();
    assert!(u32::try_from(area).is_ok(), "grid area must fit in u32 cell indices");
    let len = usize::try_from(area).expect("grid area fits in usize");
    let words = vec![0_u64; len.div_ceil(CELLS_PER_WORD)].into_boxed_slice();
    Self { size, len, words }
  }

  pub(super) const fn size(&self) -> Size<u32> {
    self.size
  }

  #[inline]
  pub(super) const fn index(&self, x: u32, y: u32) -> usize {
    (y as usize) * (self.size.width as usize) + (x as usize)
  }

  #[inline]
  pub(super) const fn index_u32(&self, x: u32, y: u32) -> u32 {
    y * self.size.width + x
  }

  #[inline]
  pub(super) fn get(&self, idx: usize) -> CellState {
    debug_assert!(idx < self.len, "cell index out of bounds");
    let shift = (idx & (CELLS_PER_WORD - 1)) << 1;
    let bits = ((self.words[idx >> 5] >> shift) & 0b11) as u8;
    CellState::from_bits(bits)
  }

  #[inline]
  pub(super) fn set(&mut self, idx: usize, state: CellState) {
    debug_assert!(idx < self.len, "cell index out of bounds");
    let word = &mut self.words[idx >> 5];
    let shift = (idx & (CELLS_PER_WORD - 1)) << 1;
    *word = (*word & !(0b11_u64 << shift)) | (u64::from(state as u8) << shift);
  }

  /// Fills cells `[start_x, end_x)` on row `y` with `state`.
  pub(super) fn fill_row_range(&mut self, y: u32, start_x: u32, end_x: u32, state: CellState) {
    debug_assert!(y < self.size.height && end_x <= self.size.width, "row range out of bounds");
    if start_x >= end_x {
      return;
    }
    let mut idx = self.index(start_x, y);
    let end = idx + (end_x - start_x) as usize;
    while idx < end && (idx & (CELLS_PER_WORD - 1)) != 0 {
      self.set(idx, state);
      idx += 1;
    }
    let pattern = u64::from(state as u8) * REPEAT_2BIT_MULTIPLIER;
    while idx + CELLS_PER_WORD <= end {
      self.words[idx >> 5] = pattern;
      idx += CELLS_PER_WORD;
    }
    while idx < end {
      self.set(idx, state);
      idx += 1;
    }
  }

  /// Counts cells currently in `Unvisited` or `Enqueued` state using word-wide bitmasks.
  pub(super) fn count_pending(&self) -> u64 {
    let evaluated: u64 =
      self.words.iter().map(|&word| u64::from((word & EVALUATED_HIGH_BITS).count_ones())).sum();
    u64::try_from(self.len).expect("grid length fits in u64") - evaluated
  }

  /// Returns the tight bounding rectangle enclosing all pending (`Unvisited` or `Enqueued`) cells.
  pub(super) fn active_bounds(&self) -> Option<Rect<u32>> {
    let width = self.size.width;
    let (mut min_x, mut min_y) = (u32::MAX, u32::MAX);
    let (mut max_x, mut max_y) = (0_u32, 0_u32);
    let mut found = false;

    for (word_idx, &word) in self.words.iter().enumerate() {
      let mut pending_high_bits = (!word) & EVALUATED_HIGH_BITS;
      if pending_high_bits == 0 {
        continue;
      }
      let base = word_idx * CELLS_PER_WORD;
      let valid_in_word = (self.len - base).min(CELLS_PER_WORD);
      if valid_in_word < CELLS_PER_WORD {
        pending_high_bits &= (1_u64 << (valid_in_word * 2)) - 1;
        if pending_high_bits == 0 {
          continue;
        }
      }

      #[expect(clippy::cast_possible_truncation, reason = "grid area is validated to fit in u32")]
      let first_idx = (base + ((pending_high_bits.trailing_zeros() as usize) >> 1)) as u32;
      #[expect(clippy::cast_possible_truncation, reason = "grid area is validated to fit in u32")]
      let last_idx = (base + ((pending_high_bits.ilog2() as usize) >> 1)) as u32;
      let first_row = first_idx / width;
      let last_row = last_idx / width;
      if !found {
        min_y = first_row;
        found = true;
      }
      max_y = last_row;

      if first_row == last_row {
        min_x = min_x.min(first_idx - first_row * width);
        max_x = max_x.max(last_idx - last_row * width);
      } else {
        while pending_high_bits != 0 {
          let bit = pending_high_bits.trailing_zeros() as usize;
          pending_high_bits &= pending_high_bits - 1;
          #[expect(
            clippy::cast_possible_truncation,
            reason = "grid area is validated to fit in u32"
          )]
          let idx = (base + (bit >> 1)) as u32;
          let gx = idx % width;
          min_x = min_x.min(gx);
          max_x = max_x.max(gx);
        }
      }
    }

    found
      .then(|| Rect::new(Point::new(min_x, min_y), Size::new(max_x - min_x + 1, max_y - min_y + 1)))
  }

  #[must_use]
  pub(super) fn slice(&self, sub_rect: Rect<u32>) -> Self {
    let Rect { origin: Point { x: ox, y: oy }, size } = sub_rect;
    assert!(
      ox.saturating_add(size.width) <= self.size.width
        && oy.saturating_add(size.height) <= self.size.height,
      "sub-grid rect must lie within parent grid bounds"
    );
    let mut sliced = Self::new(size);
    let mut dst_idx = 0_usize;
    for row in oy..(oy + size.height) {
      let src_row_start = self.index(ox, row);
      for col in 0..(size.width as usize) {
        sliced.set(dst_idx, self.get(src_row_start + col));
        dst_idx += 1;
      }
    }
    sliced
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_packed_cell_grid_get_set_fill_and_word_boundaries() {
    let mut grid = PackedCellGrid::new(Size::new(70, 3));
    assert_eq!(grid.count_pending(), 210);
    assert_eq!(grid.words.len(), 7);

    let states =
      [CellState::Unvisited, CellState::Enqueued, CellState::Escaped, CellState::Trapped];
    for idx in 0..210 {
      grid.set(idx, states[idx % states.len()]);
    }
    for idx in 0..210 {
      assert_eq!(grid.get(idx), states[idx % states.len()]);
    }
    // 210 = 52 * 4 + 2, so indices 0,1 mod 4 give 53 * 2 = 106 pending cells.
    assert_eq!(grid.count_pending(), 106);

    // Row 1 indices 72..138 span an unaligned prefix (72..96), full 32-cell word (96..128), and
    // suffix (128..138).
    grid.fill_row_range(1, 2, 68, CellState::Trapped);
    for x in 2..68 {
      assert_eq!(grid.get(grid.index(x, 1)), CellState::Trapped);
    }
    assert_eq!(grid.get(grid.index(1, 1)), states[grid.index(1, 1) % 4]);
    assert_eq!(grid.get(grid.index(68, 1)), states[grid.index(68, 1) % 4]);

    let before_empty = grid.clone();
    grid.fill_row_range(1, 5, 5, CellState::Escaped);
    assert_eq!(grid, before_empty);
  }

  #[test]
  fn test_packed_cell_grid_active_bounds_and_slice() {
    let mut grid = PackedCellGrid::new(Size::new(11, 7));
    for y in 0..7 {
      grid.fill_row_range(y, 0, 11, CellState::Escaped);
    }
    assert_eq!(grid.count_pending(), 0);
    assert_eq!(grid.active_bounds(), None);

    let p1 = grid.index(3, 2);
    let p2 = grid.index(8, 5);
    grid.set(p1, CellState::Unvisited);
    grid.set(p2, CellState::Enqueued);
    assert_eq!(grid.count_pending(), 2);
    assert_eq!(grid.active_bounds(), Some(Rect::new(Point::new(3, 2), Size::new(6, 4))));

    let sub = grid.slice(Rect::new(Point::new(3, 2), Size::new(6, 4)));
    assert_eq!(sub.size(), Size::new(6, 4));
    assert_eq!(sub.get(sub.index(0, 0)), CellState::Unvisited);
    assert_eq!(sub.get(sub.index(5, 3)), CellState::Enqueued);
    assert_eq!(sub.get(sub.index(1, 1)), CellState::Escaped);
    assert_eq!(sub.count_pending(), 2);

    // Multi-row cells within word 0 with inverted x ordering: (10, 0) at idx 10 and (1, 1) at idx
    // 12.
    grid.set(p1, CellState::Escaped);
    grid.set(p2, CellState::Escaped);
    let top_right = grid.index(10, 0);
    let next_row_left = grid.index(1, 1);
    grid.set(top_right, CellState::Unvisited);
    grid.set(next_row_left, CellState::Enqueued);
    assert_eq!(grid.active_bounds(), Some(Rect::new(Point::new(1, 0), Size::new(10, 2))));

    // Pending cell in the partial trailing word (77 cells => word 2 holds valid indices 64..77,
    // padding 77..96).
    grid.set(top_right, CellState::Escaped);
    grid.set(next_row_left, CellState::Escaped);
    let trailing = grid.index(9, 6);
    grid.set(trailing, CellState::Unvisited);
    assert_eq!(grid.active_bounds(), Some(Rect::new(Point::new(9, 6), Size::new(1, 1))));
  }
}
