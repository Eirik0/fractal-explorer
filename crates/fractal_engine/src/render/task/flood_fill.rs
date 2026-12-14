use std::collections::VecDeque;

use fractal_core::{Interrupt, Point, Rect, SafeImageView, Size};

#[cfg(test)]
use super::super::pass::PASSES;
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

  fn restore_interrupted(&mut self, idx: u32) {
    match self.order {
      FloodFillOrder::BreadthFirst => self.frontier.push_front(idx),
      FloodFillOrder::DepthFirst => self.frontier.push_back(idx),
    }
  }

  fn mark_evaluated(&mut self, idx: u32, cell: Point<u32>, escaped: bool) {
    self.cells.set(idx as usize, if escaped { CellState::Escaped } else { CellState::Trapped });

    if !escaped {
      return;
    }

    match self.order {
      FloodFillOrder::BreadthFirst => self.enqueue_neighbors_clockwise(idx, cell),
      FloodFillOrder::DepthFirst => self.enqueue_neighbors_row_major(idx, cell),
    }
  }

  fn fill_unvisited_as_trapped(&self, sampler: &PassSampler<'_>) {
    let Size { width, height } = self.cells.size();
    let mut skipped_cells = 0_u64;
    let mut idx = 0_usize;
    for gy in 0..height {
      for gx in 0..width {
        if self.cells.get(idx) == CellState::Unvisited {
          sampler.fill_trapped_cell(Point::new(gx, gy));
          skipped_cells += 1;
        }
        idx += 1;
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

  fn enqueue_neighbors_clockwise(&mut self, idx: u32, Point { x, y }: Point<u32>) {
    let Size { width, height } = self.cells.size();
    if x > 0 && x + 1 < width && y > 0 && y + 1 < height {
      self.enqueue_index(idx - width);
      self.enqueue_index(idx - width + 1);
      self.enqueue_index(idx + 1);
      self.enqueue_index(idx + width + 1);
      self.enqueue_index(idx + width);
      self.enqueue_index(idx + width - 1);
      self.enqueue_index(idx - 1);
      self.enqueue_index(idx - width - 1);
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

  fn enqueue_neighbors_row_major(&mut self, idx: u32, Point { x, y }: Point<u32>) {
    let Size { width, height } = self.cells.size();
    if x > 0 && x + 1 < width && y > 0 && y + 1 < height {
      self.enqueue_index(idx - width - 1);
      self.enqueue_index(idx - width);
      self.enqueue_index(idx - width + 1);
      self.enqueue_index(idx - 1);
      self.enqueue_index(idx + 1);
      self.enqueue_index(idx + width - 1);
      self.enqueue_index(idx + width);
      self.enqueue_index(idx + width + 1);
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
  fn enqueue_index(&mut self, idx: u32) {
    if self.cells.get(idx as usize) == CellState::Unvisited {
      self.cells.set(idx as usize, CellState::Enqueued);
      self.frontier.push_back(idx);
    }
  }

  #[inline]
  const fn coords(&self, idx: u32) -> Point<u32> {
    let width = self.cells.size().width;
    Point::new(idx % width, idx / width)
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
      .filter_map(|idx| {
        let px = idx % parent_width;
        let py = idx / parent_width;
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
/// See `doc-ref: math_01_ieee754_and_kernels.md#holomorphic-open-mapping-interior-skipping`.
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

  pub(super) fn count_remaining_samples(&self, passes: PassMask) -> u64 {
    count_grid_remaining_samples(
      self.image.bounds().size,
      self.pass_index,
      passes,
      self.state.as_deref(),
    )
  }

  pub(super) fn run(mut self, ctx: &TaskContext<'_>) -> StepOutcome<Self> {
    let size = self.image.bounds().size;
    let order = self.order;
    let passes = ctx.passes();

    for (pass_index, pass) in passes.iter_from(self.pass_index) {
      let grid_size = pass.grid_size(size);
      let mut state =
        self.state.take().map_or_else(|| FloodFillState::new(grid_size, order), |boxed| *boxed);
      let sampler = PassSampler::new(ctx, &self.image, pass);

      while let Some(idx) = state.pop_next() {
        let cell = state.coords(idx);
        match sampler.evaluate_grid_cell(cell) {
          Ok(escaped) => state.mark_evaluated(idx, cell, escaped),
          Err(Interrupt::Cancel) => return StepOutcome::Cancelled,
          Err(Interrupt::Split) => {
            drop(sampler);
            state.restore_interrupted(idx);
            let (left, right) = Self::split_active(self.image, order, pass_index, passes, state);
            return StepOutcome::Split { left, right };
          }
          Err(Interrupt::Yield) => {
            drop(sampler);
            state.restore_interrupted(idx);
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
      Self { image: first_image, order, pass_index, state: first_state },
      second.map(|(second_image, second_state)| Self {
        image: second_image,
        order,
        pass_index,
        state: second_state,
      }),
    )
  }

  #[cfg(test)]
  pub(super) fn new_seeded_for_test(
    image: SafeImageView,
    order: FloodFillOrder,
    pass_index: usize,
    ctx: &TaskContext<'_>,
    steps: usize,
  ) -> Self {
    let size = image.bounds().size;
    let pass = PASSES[pass_index];
    let mut state = FloodFillState::new(pass.grid_size(size), order);
    let sampler = PassSampler::new(ctx, &image, pass);
    for _ in 0..steps {
      let idx = state.pop_next().expect("non-empty frontier");
      let cell = state.coords(idx);
      let escaped = sampler.evaluate_grid_cell(cell).expect("no interrupt");
      state.mark_evaluated(idx, cell, escaped);
    }
    drop(sampler);
    Self { image, order, pass_index, state: Some(Box::new(state)) }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_flood_fill_skips_enclosed_trapped_interior_and_preserves_distinct_orders() {
    let grid_size = Size::new(8, 8);
    let is_escaped = |p: Point<u32>| p.x == 0 || p.x == 7 || p.y == 0 || p.y == 7;

    let mut bfs_state = FloodFillState::new(grid_size, FloodFillOrder::BreadthFirst);
    let mut bfs_visited = Vec::new();
    while let Some(idx) = bfs_state.pop_next() {
      let cell = bfs_state.coords(idx);
      bfs_visited.push(cell);
      bfs_state.mark_evaluated(idx, cell, is_escaped(cell));
    }

    let mut dfs_state = FloodFillState::new(grid_size, FloodFillOrder::DepthFirst);
    let mut dfs_visited = Vec::new();
    while let Some(idx) = dfs_state.pop_next() {
      let cell = dfs_state.coords(idx);
      dfs_visited.push(cell);
      dfs_state.mark_evaluated(idx, cell, is_escaped(cell));
    }

    // Breadth-first starts clockwise at (0, 0) -> (1, 0), whereas depth-first pops (7, 6) from the
    // right edge first.
    assert_eq!(&bfs_visited[..3], &[Point::new(0, 0), Point::new(1, 0), Point::new(2, 0)]);
    assert_eq!(dfs_visited[0], Point::new(7, 6));
    assert_ne!(bfs_visited, dfs_visited);
    assert_eq!(bfs_visited.len(), 48);
    assert_eq!(dfs_visited.len(), 48);
    assert_eq!(bfs_state.pending_cells(), 16);
    assert_eq!(dfs_state.pending_cells(), 16);
  }
}
