use std::collections::VecDeque;
use std::sync::Arc;

use super::super::config::RenderConfig;
use super::super::pass::PASSES;
use super::grid::{count_grid_remaining_samples, slice_grid, split_active_grid};
use super::sampler::{PassSampler, TaskControl, interrupt};
use super::{RenderResult, RenderWork};
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::safe_image::SafeImageView;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FloodFillOrder {
  BreadthFirst,
  DepthFirst,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CellStatus {
  Enqueued,
  Escaped,
  Trapped,
  Unvisited,
}

#[derive(Debug)]
struct FloodFillState {
  grid_size: Size<u32>,
  order: FloodFillOrder,
  status: Vec<CellStatus>,
  frontier: VecDeque<Point<u32>>,
}

impl FloodFillState {
  fn new(grid_size: Size<u32>, order: FloodFillOrder) -> Self {
    let cell_count = usize::try_from(grid_size.area()).expect("grid area fits in usize");
    let perimeter_capacity = (grid_size.width as usize + grid_size.height as usize) * 2;
    let mut state = Self {
      grid_size,
      order,
      status: vec![CellStatus::Unvisited; cell_count],
      frontier: VecDeque::with_capacity(perimeter_capacity),
    };
    state.enqueue_perimeter();
    state
  }

  fn enqueue(&mut self, x: u32, y: u32) {
    let idx = (y as usize) * (self.grid_size.width as usize) + (x as usize);
    if self.status[idx] == CellStatus::Unvisited {
      self.status[idx] = CellStatus::Enqueued;
      self.frontier.push_back(Point::new(x, y));
    }
  }

  fn enqueue_perimeter(&mut self) {
    match self.order {
      FloodFillOrder::BreadthFirst => self.enqueue_perimeter_clockwise(),
      FloodFillOrder::DepthFirst => self.enqueue_perimeter_opposite_edges(),
    }
  }

  fn enqueue_perimeter_clockwise(&mut self) {
    let Size { width, height } = self.grid_size;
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
    let Size { width, height } = self.grid_size;
    for x in 0..width {
      self.enqueue(x, 0);
      self.enqueue(x, height - 1);
    }
    for y in 1..height.saturating_sub(1) {
      self.enqueue(0, y);
      self.enqueue(width - 1, y);
    }
  }

  fn pop_next(&mut self) -> Option<Point<u32>> {
    match self.order {
      FloodFillOrder::BreadthFirst => self.frontier.pop_front(),
      FloodFillOrder::DepthFirst => self.frontier.pop_back(),
    }
  }

  fn restore_interrupted(&mut self, cell: Point<u32>) {
    match self.order {
      FloodFillOrder::BreadthFirst => self.frontier.push_front(cell),
      FloodFillOrder::DepthFirst => self.frontier.push_back(cell),
    }
  }

  fn mark_evaluated(&mut self, cell: Point<u32>, escaped: bool) {
    let idx = (cell.y as usize) * (self.grid_size.width as usize) + (cell.x as usize);
    self.status[idx] = if escaped { CellStatus::Escaped } else { CellStatus::Trapped };

    if !escaped {
      return;
    }

    match self.order {
      FloodFillOrder::BreadthFirst => self.enqueue_neighbors_clockwise(cell),
      FloodFillOrder::DepthFirst => self.enqueue_neighbors_row_major(cell),
    }
  }

  fn enqueue_neighbors_clockwise(&mut self, Point { x, y }: Point<u32>) {
    let Size { width, height } = self.grid_size;
    if x > 0 && x + 1 < width && y > 0 && y + 1 < height {
      self.enqueue(x, y - 1);
      self.enqueue(x + 1, y - 1);
      self.enqueue(x + 1, y);
      self.enqueue(x + 1, y + 1);
      self.enqueue(x, y + 1);
      self.enqueue(x - 1, y + 1);
      self.enqueue(x - 1, y);
      self.enqueue(x - 1, y - 1);
      return;
    }

    if y > 0 {
      self.enqueue(x, y - 1);
    }
    if x + 1 < width && y > 0 {
      self.enqueue(x + 1, y - 1);
    }
    if x + 1 < width {
      self.enqueue(x + 1, y);
    }
    if x + 1 < width && y + 1 < height {
      self.enqueue(x + 1, y + 1);
    }
    if y + 1 < height {
      self.enqueue(x, y + 1);
    }
    if x > 0 && y + 1 < height {
      self.enqueue(x - 1, y + 1);
    }
    if x > 0 {
      self.enqueue(x - 1, y);
    }
    if x > 0 && y > 0 {
      self.enqueue(x - 1, y - 1);
    }
  }

  fn enqueue_neighbors_row_major(&mut self, Point { x, y }: Point<u32>) {
    let Size { width, height } = self.grid_size;
    if x > 0 && x + 1 < width && y > 0 && y + 1 < height {
      self.enqueue(x - 1, y - 1);
      self.enqueue(x, y - 1);
      self.enqueue(x + 1, y - 1);
      self.enqueue(x - 1, y);
      self.enqueue(x + 1, y);
      self.enqueue(x - 1, y + 1);
      self.enqueue(x, y + 1);
      self.enqueue(x + 1, y + 1);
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

  fn pending_cells(&self) -> u64 {
    self.status.iter().filter(|&&status| matches!(status, CellStatus::Unvisited | CellStatus::Enqueued)).count() as u64
  }

  fn active_bounds(&self) -> Rect<u32> {
    let (mut min_x, mut min_y) = (u32::MAX, u32::MAX);
    let (mut max_x, mut max_y) = (0_u32, 0_u32);
    let mut found = false;
    let mut idx = 0_usize;

    for gy in 0..self.grid_size.height {
      for gx in 0..self.grid_size.width {
        if matches!(self.status[idx], CellStatus::Unvisited | CellStatus::Enqueued) {
          min_x = min_x.min(gx);
          min_y = min_y.min(gy);
          max_x = max_x.max(gx);
          max_y = max_y.max(gy);
          found = true;
        }
        idx += 1;
      }
    }

    assert!(found, "interrupted flood-fill state must have pending cells");
    Rect::new(Point::new(min_x, min_y), Size::new(max_x - min_x + 1, max_y - min_y + 1))
  }

  fn slice(&self, sub_rect: Rect<u32>) -> Self {
    let Rect { origin: Point { x: ox, y: oy }, size } = sub_rect;
    let status = slice_grid(&self.status, self.grid_size.width, sub_rect);

    let end_x = ox + size.width;
    let end_y = oy + size.height;
    let frontier = self
      .frontier
      .iter()
      .copied()
      .filter(|p| p.x >= ox && p.x < end_x && p.y >= oy && p.y < end_y)
      .map(|p| Point::new(p.x - ox, p.y - oy))
      .collect();

    let mut sliced = Self { grid_size: size, order: self.order, status, frontier };
    sliced.enqueue_perimeter();
    sliced
  }

  fn fill_unvisited_as_trapped(&self, sampler: &PassSampler<'_>) {
    let mut skipped_cells = 0_u64;
    let mut idx = 0_usize;
    for gy in 0..self.grid_size.height {
      for gx in 0..self.grid_size.width {
        if self.status[idx] == CellStatus::Unvisited {
          sampler.fill_trapped_cell(Point::new(gx, gy));
          skipped_cells += 1;
        }
        idx += 1;
      }
    }
    sampler.record_skipped_cells(skipped_cells);
  }
}

#[derive(Debug)]
pub struct FloodFillWork {
  image: SafeImageView,
  order: FloodFillOrder,
  pass_index: usize,
  state: Option<Box<FloodFillState>>,
}

impl FloodFillWork {
  pub const fn new(image: SafeImageView, order: FloodFillOrder, pass_index: usize) -> Self {
    Self { image, order, pass_index, state: None }
  }

  pub const fn image(&self) -> &SafeImageView {
    &self.image
  }

  pub fn count_remaining_samples(&self) -> u64 {
    count_grid_remaining_samples(
      self.image.bounds().size,
      self.pass_index,
      self.state.as_deref(),
      FloodFillState::pending_cells,
    )
  }

  fn split_active(
    image: SafeImageView,
    order: FloodFillOrder,
    pass_index: usize,
    state: FloodFillState,
  ) -> (Self, Option<Self>) {
    let ((first_image, first_state), second) =
      split_active_grid(image, pass_index, state, |s| s.grid_size, FloodFillState::active_bounds, FloodFillState::slice);
    (
      Self { image: first_image, order, pass_index, state: first_state },
      second.map(|(second_image, second_state)| Self { image: second_image, order, pass_index, state: second_state }),
    )
  }
}

#[derive(Debug)]
pub struct FloodFillTask {
  pub config: RenderConfig,
  pub work: FloodFillWork,
  pub cartesian_space: CartesianSpace,
  pub control: Arc<TaskControl>,
}

impl FloodFillTask {
  pub fn run(mut self) -> RenderResult {
    let size = self.work.image.bounds().size;
    let order = self.work.order;

    for (pass_index, &pass) in PASSES.iter().enumerate().skip(self.work.pass_index) {
      let grid_size = Size::new(size.width.div_ceil(pass.step), size.height.div_ceil(pass.step));
      let mut state = if pass_index == self.work.pass_index {
        self.work.state.take().map_or_else(|| FloodFillState::new(grid_size, order), |boxed| *boxed)
      } else {
        FloodFillState::new(grid_size, order)
      };

      let sampler = PassSampler::new(&self.config, self.cartesian_space, &self.control, &self.work.image, pass);

      while let Some(cell) = state.pop_next() {
        match sampler.evaluate_grid_cell(cell) {
          Ok(escaped) => state.mark_evaluated(cell, escaped),
          Err(flag) => {
            if flag == interrupt::CANCEL {
              return RenderResult::Cancelled;
            }
            state.restore_interrupted(cell);
            let (left_work, right_work) = FloodFillWork::split_active(self.work.image, order, pass_index, state);
            return RenderResult::split(
              RenderWork::FloodFill { work: left_work },
              right_work.map(|work| RenderWork::FloodFill { work }),
            );
          }
        }
      }

      state.fill_unvisited_as_trapped(&sampler);
    }

    RenderResult::Complete
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::fractals::{Fractal, Julia};
  use crate::palette::{ColorStep, Palette, Rgb};
  use crate::render::config::RenderStrategy;
  use crate::render::pass::FINAL_PASS_INDEX;
  use crate::render::task::grid::test_utils::{render_complete_with_strategy, run_with_forced_splits};
  use crate::safe_image::SafeImage;

  #[test]
  fn test_flood_fill_skips_enclosed_trapped_interior_and_preserves_distinct_orders() {
    let grid_size = Size::new(8, 8);
    let is_escaped = |p: Point<u32>| p.x == 0 || p.x == 7 || p.y == 0 || p.y == 7;

    let mut bfs_state = FloodFillState::new(grid_size, FloodFillOrder::BreadthFirst);
    let mut bfs_visited = Vec::new();
    while let Some(cell) = bfs_state.pop_next() {
      bfs_visited.push(cell);
      bfs_state.mark_evaluated(cell, is_escaped(cell));
    }

    let mut dfs_state = FloodFillState::new(grid_size, FloodFillOrder::DepthFirst);
    let mut dfs_visited = Vec::new();
    while let Some(cell) = dfs_state.pop_next() {
      dfs_visited.push(cell);
      dfs_state.mark_evaluated(cell, is_escaped(cell));
    }

    // Breadth-first starts clockwise at (0, 0) -> (1, 0), whereas depth-first pops (7, 6) from the right edge first.
    assert_eq!(&bfs_visited[..3], &[Point::new(0, 0), Point::new(1, 0), Point::new(2, 0)]);
    assert_eq!(dfs_visited[0], Point::new(7, 6));
    assert_ne!(bfs_visited, dfs_visited);
    assert_eq!(bfs_visited.len(), 48);
    assert_eq!(dfs_visited.len(), 48);
    assert_eq!(bfs_state.pending_cells(), 16);
    assert_eq!(dfs_state.pending_cells(), 16);
  }

  #[test]
  fn test_flood_fill_matches_scanline_across_fractals_and_black_palette() {
    let mut config = RenderConfig::new(1);
    config.max_iterations = 64;
    config.palette = Arc::new(Palette::new(&[
      ColorStep { color: Rgb::new(0, 0, 0), steps: 4 },
      ColorStep { color: Rgb::new(220, 120, 40), steps: 8 },
    ]));

    for (size, bounds, fractal) in [
      (Size::new(29, 23), Rect::new(Point::new(-2.0, -1.5), Size::new(3.0, 3.0)), Fractal::Mandelbrot),
      (
        Size::new(21, 27),
        Rect::new(Point::new(-1.6, -1.6), Size::new(3.2, 3.2)),
        Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } },
      ),
    ] {
      config.fractal = fractal;
      let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
      let bfs = render_complete_with_strategy(size, bounds, &config, RenderStrategy::FloodFillBreadthFirst);
      let dfs = render_complete_with_strategy(size, bounds, &config, RenderStrategy::FloodFillDepthFirst);
      assert_eq!(bfs, expected);
      assert_eq!(dfs, expected);
    }
  }

  #[test]
  fn test_flood_fill_mid_pass_splits_preserve_exact_pixels() {
    let mut config = RenderConfig::new(4);
    config.max_iterations = 48;
    let size = Size::new(20, 14);
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
    let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
    let cartesian_space = CartesianSpace::new(size, bounds);

    for order in [FloodFillOrder::BreadthFirst, FloodFillOrder::DepthFirst] {
      let coarse_image = Arc::new(SafeImage::new(size));
      run_with_forced_splits(
        &config,
        cartesian_space,
        RenderWork::FloodFill { work: FloodFillWork::new(coarse_image.as_view(), order, 1) },
      );
      assert_eq!(coarse_image.pixels().collect::<Vec<_>>(), expected);

      let final_image = Arc::new(SafeImage::new(size));
      let view = final_image.as_view();
      let mut partial_state = FloodFillState::new(size, order);
      let sampler_control = TaskControl::new(u64::MAX, true);
      let sampler = PassSampler::new(&config, cartesian_space, &sampler_control, &view, PASSES[FINAL_PASS_INDEX]);
      for _ in 0..45 {
        let cell = partial_state.pop_next().expect("non-empty frontier");
        let escaped = sampler.evaluate_grid_cell(cell).expect("no interrupt");
        partial_state.mark_evaluated(cell, escaped);
      }

      let final_work =
        FloodFillWork { image: view, order, pass_index: FINAL_PASS_INDEX, state: Some(Box::new(partial_state)) };
      run_with_forced_splits(&config, cartesian_space, RenderWork::FloodFill { work: final_work });
      assert_eq!(final_image.pixels().collect::<Vec<_>>(), expected);
    }
  }
}
