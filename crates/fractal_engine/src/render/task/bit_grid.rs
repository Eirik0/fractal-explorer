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
    assert!(size.width > 0, "grid width must be non-zero");
    assert!(size.height > 0, "grid height must be non-zero");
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
  pub(super) const fn index_u32(&self, x: u32, y: u32) -> u32 {
    y * self.size.width + x
  }

  /// Fills cells `[start_x, end_x)` on row `y` with `state`.
  pub(super) fn fill_row_range(&mut self, y: u32, start_x: u32, end_x: u32, state: CellState) {
    debug_assert!(y < self.size.height && end_x <= self.size.width, "row range out of bounds");
    if start_x >= end_x {
      return;
    }
    let mut index = self.index(start_x, y);
    let end = index + (end_x - start_x) as usize;
    while index < end && (index & (CELLS_PER_WORD - 1)) != 0 {
      self.set(index, state);
      index += 1;
    }
    let pattern = u64::from(state as u8) * REPEAT_2BIT_MULTIPLIER;
    while index + CELLS_PER_WORD <= end {
      self.words[index >> 5] = pattern;
      index += CELLS_PER_WORD;
    }
    while index < end {
      self.set(index, state);
      index += 1;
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

    for (word_index, &word) in self.words.iter().enumerate() {
      let mut pending_high_bits = (!word) & EVALUATED_HIGH_BITS;
      if pending_high_bits == 0 {
        continue;
      }
      let base = word_index * CELLS_PER_WORD;
      let valid_in_word = (self.len - base).min(CELLS_PER_WORD);
      if valid_in_word < CELLS_PER_WORD {
        pending_high_bits &= (1_u64 << (valid_in_word * 2)) - 1;
        if pending_high_bits == 0 {
          continue;
        }
      }

      #[expect(clippy::cast_possible_truncation, reason = "grid area is validated to fit in u32")]
      let first_index = (base + ((pending_high_bits.trailing_zeros() as usize) >> 1)) as u32;
      #[expect(clippy::cast_possible_truncation, reason = "grid area is validated to fit in u32")]
      let last_index = (base + ((pending_high_bits.ilog2() as usize) >> 1)) as u32;
      let first_row = first_index / width;
      let last_row = last_index / width;
      if !found {
        min_y = first_row;
        found = true;
      }
      max_y = last_row;

      if first_row == last_row {
        min_x = min_x.min(first_index - first_row * width);
        max_x = max_x.max(last_index - last_row * width);
      } else {
        while pending_high_bits != 0 {
          let bit = pending_high_bits.trailing_zeros() as usize;
          pending_high_bits &= pending_high_bits - 1;
          #[expect(
            clippy::cast_possible_truncation,
            reason = "grid area is validated to fit in u32"
          )]
          let cell_index = (base + (bit >> 1)) as u32;
          let gx = cell_index % width;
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
      ox.saturating_add(size.width) <= self.size.width,
      "sub-grid rect x range must lie within parent grid bounds"
    );
    assert!(
      oy.saturating_add(size.height) <= self.size.height,
      "sub-grid rect y range must lie within parent grid bounds"
    );
    let mut sliced = Self::new(size);
    let mut destination_index = 0_usize;
    for row in oy..(oy + size.height) {
      let source_row_start = self.index(ox, row);
      for column in 0..(size.width as usize) {
        sliced.set(destination_index, self.get(source_row_start + column));
        destination_index += 1;
      }
    }
    sliced
  }

  #[inline]
  pub(super) const fn index(&self, x: u32, y: u32) -> usize {
    (y as usize) * (self.size.width as usize) + (x as usize)
  }

  #[inline]
  pub(super) fn get(&self, index: usize) -> CellState {
    debug_assert!(index < self.len, "cell index out of bounds");
    let shift = (index & (CELLS_PER_WORD - 1)) << 1;
    let bits = ((self.words[index >> 5] >> shift) & 0b11) as u8;
    CellState::from_bits(bits)
  }

  #[inline]
  pub(super) fn set(&mut self, index: usize, state: CellState) {
    debug_assert!(index < self.len, "cell index out of bounds");
    let word = &mut self.words[index >> 5];
    let shift = (index & (CELLS_PER_WORD - 1)) << 1;
    *word = (*word & !(0b11_u64 << shift)) | (u64::from(state as u8) << shift);
  }
}

#[cfg(test)]
#[path = "bit_grid_test.rs"]
mod tests;
