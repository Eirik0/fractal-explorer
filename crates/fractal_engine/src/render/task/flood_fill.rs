use std::collections::VecDeque;

use fractal_core::{Interrupt, Point, Rect, SafeImageView, Size};

use super::super::pass::PassMask;
use super::bit_grid::{CellState, PackedCellGrid};
use super::context::{StepOutcome, TaskContext};
use super::grid::{GridState, count_grid_remaining_samples, split_active_grid};
use super::sampler::PassSampler;

const CLOCKWISE_OFFSETS: [(i32, i32); 8] =
  [(0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1)];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FloodFillOrder {
  BreadthFirst,
  DepthFirst,
}

#[derive(Debug)]
struct FloodFillState {
  order: FloodFillOrder,
  cells: PackedCellGrid,
  frontier: VecDeque<u32>,
}

impl FloodFillState {
  fn new(grid_size: Size<u32>, order: FloodFillOrder) -> Self {
    let perimeter_capacity = (grid_size.width as usize + grid_size.height as usize) * 2;
    let mut state = Self {
      order,
      cells: PackedCellGrid::new(grid_size),
      frontier: VecDeque::with_capacity(perimeter_capacity),
    };
    state.enqueue_perimeter();
    state
  }

  fn pop_next(&mut self) -> Option<u32> {
    match self.order {
      FloodFillOrder::BreadthFirst => self.frontier.pop_front(),
      FloodFillOrder::DepthFirst => self.frontier.pop_back(),
    }
  }

  fn restore_interrupted(&mut self, index: u32) {
    match self.order {
      FloodFillOrder::BreadthFirst => self.frontier.push_front(index),
      FloodFillOrder::DepthFirst => self.frontier.push_back(index),
    }
  }

  fn mark_evaluated(&mut self, index: u32, cell: Point<u32>, escaped: bool) {
    self.cells.set(index as usize, if escaped { CellState::Escaped } else { CellState::Trapped });

    if !escaped {
      return;
    }

    match self.order {
      FloodFillOrder::BreadthFirst => self.enqueue_neighbors_clockwise(index, cell),
      FloodFillOrder::DepthFirst => self.enqueue_neighbors_row_major(index, cell),
    }
  }

  fn fill_unvisited_as_trapped(&self, sampler: &PassSampler<'_>) {
    let Size { width, height } = self.cells.size();
    let mut skipped_cells = 0_u64;
    let mut index = 0_usize;
    for gy in 0..height {
      for gx in 0..width {
        if self.cells.get(index) == CellState::Unvisited {
          sampler.fill_trapped_cell(Point::new(gx, gy));
          skipped_cells += 1;
        }
        index += 1;
      }
    }
    sampler.record_skipped_cells(skipped_cells);
  }

  fn enqueue_perimeter(&mut self) {
    match self.order {
      FloodFillOrder::BreadthFirst => self.enqueue_perimeter_clockwise(),
      FloodFillOrder::DepthFirst => self.enqueue_perimeter_opposite_edges(),
    }
  }

  fn enqueue_perimeter_clockwise(&mut self) {
    let Size { width, height } = self.cells.size();
    for x in 0..width {
      self.enqueue(x, 0);
    }
    for y in 1..height {
      self.enqueue(width - 1, y);
    }
    if height > 1 {
      for x in (0..width - 1).rev() {
        self.enqueue(x, height - 1);
      }
    }
    if width > 1 {
      for y in (1..height - 1).rev() {
        self.enqueue(0, y);
      }
    }
  }

  fn enqueue_perimeter_opposite_edges(&mut self) {
    let Size { width, height } = self.cells.size();
    for x in 0..width {
      self.enqueue(x, 0);
      self.enqueue(x, height - 1);
    }
    for y in 1..height.saturating_sub(1) {
      self.enqueue(0, y);
      self.enqueue(width - 1, y);
    }
  }

  fn enqueue_neighbors_clockwise(&mut self, index: u32, Point { x, y }: Point<u32>) {
    let Size { width, height } = self.cells.size();
    if x > 0 && x + 1 < width && y > 0 && y + 1 < height {
      self.enqueue_index(index - width);
      self.enqueue_index(index - width + 1);
      self.enqueue_index(index + 1);
      self.enqueue_index(index + width + 1);
      self.enqueue_index(index + width);
      self.enqueue_index(index + width - 1);
      self.enqueue_index(index - 1);
      self.enqueue_index(index - width - 1);
      return;
    }

    for (dx, dy) in CLOCKWISE_OFFSETS {
      if let Some(nx) = x.checked_add_signed(dx)
        && let Some(ny) = y.checked_add_signed(dy)
        && nx < width
        && ny < height
      {
        self.enqueue(nx, ny);
      }
    }
  }

  fn enqueue_neighbors_row_major(&mut self, index: u32, Point { x, y }: Point<u32>) {
    let Size { width, height } = self.cells.size();
    if x > 0 && x + 1 < width && y > 0 && y + 1 < height {
      self.enqueue_index(index - width - 1);
      self.enqueue_index(index - width);
      self.enqueue_index(index - width + 1);
      self.enqueue_index(index - 1);
      self.enqueue_index(index + 1);
      self.enqueue_index(index + width - 1);
      self.enqueue_index(index + width);
      self.enqueue_index(index + width + 1);
      return;
    }

    let min_x = x.saturating_sub(1);
    let max_x = (x + 1).min(width - 1);
    let min_y = y.saturating_sub(1);
    let max_y = (y + 1).min(height - 1);
    for ny in min_y..=max_y {
      for nx in min_x..=max_x {
        self.enqueue(nx, ny);
      }
    }
  }

  #[inline]
  fn enqueue(&mut self, x: u32, y: u32) {
    self.enqueue_index(self.cells.index_u32(x, y));
  }

  #[inline]
  fn enqueue_index(&mut self, index: u32) {
    if self.cells.get(index as usize) == CellState::Unvisited {
      self.cells.set(index as usize, CellState::Enqueued);
      self.frontier.push_back(index);
    }
  }

  #[inline]
  const fn coords(&self, index: u32) -> Point<u32> {
    let width = self.cells.size().width;
    Point::new(index % width, index / width)
  }
}

impl GridState for FloodFillState {
  fn grid_size(&self) -> Size<u32> {
    self.cells.size()
  }

  fn pending_cells(&self) -> u64 {
    self.cells.count_pending()
  }

  fn active_bounds(&self) -> Rect<u32> {
    self.cells.active_bounds().expect("interrupted flood-fill state must have pending cells")
  }

  fn slice(&self, sub_rect: Rect<u32>) -> Self {
    let Rect { origin: Point { x: ox, y: oy }, size } = sub_rect;
    let cells = self.cells.slice(sub_rect);
    let parent_width = self.cells.size().width;
    let sub_width = size.width;
    let end_x = ox + size.width;
    let end_y = oy + size.height;

    let frontier = self
      .frontier
      .iter()
      .copied()
      .filter_map(|index| {
        let px = index % parent_width;
        let py = index / parent_width;
        (px >= ox && px < end_x && py >= oy && py < end_y)
          .then(|| (py - oy) * sub_width + (px - ox))
      })
      .collect();

    let mut sliced = Self { order: self.order, cells, frontier };
    sliced.enqueue_perimeter();
    sliced
  }
}

/// 8-connected exterior flood-fill strategy that skips enclosed holomorphic interior components.
///
/// `proof-ref: math_01#holomorphic-open-mapping-interior-skipping`
#[derive(Debug)]
pub(super) struct FloodFillWork {
  image: SafeImageView,
  order: FloodFillOrder,
  pass_index: usize,
  state: Option<Box<FloodFillState>>,
}

impl FloodFillWork {
  pub(super) const fn new(image: SafeImageView, order: FloodFillOrder, pass_index: usize) -> Self {
    Self { image, order, pass_index, state: None }
  }

  pub(super) const fn image(&self) -> &SafeImageView {
    &self.image
  }

  pub(super) const fn pass_index(&self) -> usize {
    self.pass_index
  }

  pub(super) fn count_remaining_samples(&self, passes: PassMask) -> u64 {
    count_grid_remaining_samples(
      self.image.bounds().size,
      self.pass_index,
      passes,
      self.state.as_deref(),
    )
  }

  pub(super) fn run(mut self, context: &TaskContext<'_>) -> StepOutcome<Self> {
    let size = self.image.bounds().size;
    let order = self.order;
    let passes = context.passes();

    for (pass_index, pass) in passes.iter_from(self.pass_index) {
      let grid_size = pass.grid_size(size);
      let mut state =
        self.state.take().map_or_else(|| FloodFillState::new(grid_size, order), |boxed| *boxed);
      let sampler = PassSampler::new(context, &self.image, pass_index, pass);

      while let Some(index) = state.pop_next() {
        let cell = state.coords(index);
        match sampler.evaluate_grid_cell(cell) {
          Ok(escaped) => state.mark_evaluated(index, cell, escaped),
          Err(Interrupt::Cancel) => return StepOutcome::Cancelled,
          Err(Interrupt::Split) => {
            drop(sampler);
            state.restore_interrupted(index);
            let (left, right) = Self::split_active(self.image, order, pass_index, passes, state);
            return StepOutcome::Split { left, right };
          }
          Err(Interrupt::Yield) => {
            drop(sampler);
            state.restore_interrupted(index);
            return StepOutcome::Yield {
              work: Self { image: self.image, order, pass_index, state: Some(Box::new(state)) },
            };
          }
        }
      }

      state.fill_unvisited_as_trapped(&sampler);
    }

    StepOutcome::Complete
  }

  fn split_active(
    image: SafeImageView,
    order: FloodFillOrder,
    pass_index: usize,
    passes: PassMask,
    state: FloodFillState,
  ) -> (Self, Option<Self>) {
    let ((first_image, first_state), second) = split_active_grid(image, pass_index, passes, state);
    (
      Self { image: first_image, order, pass_index, state: Some(first_state) },
      second.map(|(second_image, second_state)| Self {
        image: second_image,
        order,
        pass_index,
        state: Some(second_state),
      }),
    )
  }
}

#[cfg(test)]
#[path = "flood_fill_test.rs"]
mod tests;
