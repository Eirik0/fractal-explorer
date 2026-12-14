use fractal_core::{Interrupt, Point, Rect, SafeImageView, Size};

#[cfg(test)]
use super::super::pass::PASSES;
use super::super::pass::PassMask;
use super::bit_grid::{CellState, PackedCellGrid};
use super::context::{StepOutcome, TaskContext};
use super::grid::{GridState, count_grid_remaining_samples, split_active_grid};
use super::sampler::PassSampler;

#[derive(Debug)]
struct MarianiSilverState {
  cells: PackedCellGrid,
  rectangles: Vec<Rect<u32>>,
}

impl MarianiSilverState {
  fn new(grid_size: Size<u32>) -> Self {
    Self {
      cells: PackedCellGrid::new(grid_size),
      rectangles: vec![Rect::new(Point::new(0, 0), grid_size)],
    }
  }

  fn process_rect(&mut self, sampler: &PassSampler<'_>, rect: Rect<u32>) -> Result<(), Interrupt> {
    if rect.size.width <= 2 || rect.size.height <= 2 {
      return self.evaluate_all_cells(sampler, rect);
    }

    if self.is_perimeter_trapped(sampler, rect)? {
      self.fill_trapped_interior(sampler, rect);
    } else {
      self.subdivide(rect);
    }
    Ok(())
  }

  fn evaluate_all_cells(
    &mut self,
    sampler: &PassSampler<'_>,
    rect: Rect<u32>,
  ) -> Result<(), Interrupt> {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;
    for cy in y..(y + height) {
      for cx in x..(x + width) {
        self.inspect_cell(sampler, Point::new(cx, cy))?;
      }
    }
    Ok(())
  }

  fn is_perimeter_trapped(
    &mut self,
    sampler: &PassSampler<'_>,
    rect: Rect<u32>,
  ) -> Result<bool, Interrupt> {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;
    let mut all_trapped = true;

    for cx in x..(x + width) {
      if self.inspect_cell(sampler, Point::new(cx, y))? {
        all_trapped = false;
      }
    }
    for cy in (y + 1)..(y + height) {
      if self.inspect_cell(sampler, Point::new(x + width - 1, cy))? {
        all_trapped = false;
      }
    }
    for cx in (x..(x + width - 1)).rev() {
      if self.inspect_cell(sampler, Point::new(cx, y + height - 1))? {
        all_trapped = false;
      }
    }
    for cy in ((y + 1)..(y + height - 1)).rev() {
      if self.inspect_cell(sampler, Point::new(x, cy))? {
        all_trapped = false;
      }
    }

    Ok(all_trapped)
  }

  fn fill_trapped_interior(&mut self, sampler: &PassSampler<'_>, rect: Rect<u32>) {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;
    for cy in (y + 1)..(y + height - 1) {
      self.cells.fill_row_range(cy, x + 1, x + width - 1, CellState::Trapped);
    }

    sampler
      .fill_trapped_interior(Rect::new(Point::new(x + 1, y + 1), Size::new(width - 2, height - 2)));
  }

  fn subdivide(&mut self, rect: Rect<u32>) {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;
    let half_w = width / 2;
    let half_h = height / 2;
    let rem_w = width - half_w;
    let rem_h = height - half_h;

    self.rectangles.push(Rect::new(Point::new(x + half_w, y + half_h), Size::new(rem_w, rem_h)));
    self.rectangles.push(Rect::new(Point::new(x, y + half_h), Size::new(half_w, rem_h)));
    self.rectangles.push(Rect::new(Point::new(x + half_w, y), Size::new(rem_w, half_h)));
    self.rectangles.push(Rect::new(Point::new(x, y), Size::new(half_w, half_h)));
  }

  fn inspect_cell(
    &mut self,
    sampler: &PassSampler<'_>,
    cell: Point<u32>,
  ) -> Result<bool, Interrupt> {
    let idx = self.cells.index(cell.x, cell.y);
    match self.cells.get(idx) {
      CellState::Escaped => Ok(true),
      CellState::Trapped => Ok(false),
      CellState::Unvisited => {
        let escaped = sampler.evaluate_grid_cell(cell)?;
        self.cells.set(idx, if escaped { CellState::Escaped } else { CellState::Trapped });
        Ok(escaped)
      }
      CellState::Enqueued => unreachable!("mariani-silver never marks cells enqueued"),
    }
  }
}

impl GridState for MarianiSilverState {
  fn grid_size(&self) -> Size<u32> {
    self.cells.size()
  }

  fn pending_cells(&self) -> u64 {
    self.cells.count_pending()
  }

  fn active_bounds(&self) -> Rect<u32> {
    let first = self
      .rectangles
      .first()
      .expect("interrupted mariani-silver state must have pending rectangles");
    let (mut min_x, mut min_y) = (first.origin.x, first.origin.y);
    let (mut max_x, mut max_y) =
      (first.origin.x + first.size.width, first.origin.y + first.size.height);

    for rect in &self.rectangles[1..] {
      min_x = min_x.min(rect.origin.x);
      min_y = min_y.min(rect.origin.y);
      max_x = max_x.max(rect.origin.x + rect.size.width);
      max_y = max_y.max(rect.origin.y + rect.size.height);
    }

    Rect::new(Point::new(min_x, min_y), Size::new(max_x - min_x, max_y - min_y))
  }

  fn slice(&self, sub_rect: Rect<u32>) -> Self {
    let Rect { origin: Point { x: ox, y: oy }, size } = sub_rect;
    let cells = self.cells.slice(sub_rect);

    let sub_end_x = ox + size.width;
    let sub_end_y = oy + size.height;
    let rectangles = self
      .rectangles
      .iter()
      .filter_map(|rect| {
        let start_x = rect.origin.x.max(ox);
        let start_y = rect.origin.y.max(oy);
        let end_x = (rect.origin.x + rect.size.width).min(sub_end_x);
        let end_y = (rect.origin.y + rect.size.height).min(sub_end_y);
        (start_x < end_x && start_y < end_y).then(|| {
          Rect::new(
            Point::new(start_x - ox, start_y - oy),
            Size::new(end_x - start_x, end_y - start_y),
          )
        })
      })
      .collect();

    Self { cells, rectangles }
  }
}

/// Recursive border-tracing strategy that fills enclosed interior rectangles under holomorphic
/// uniform interior coloring.
///
/// See `doc-ref: math_01_ieee754_and_kernels.md#holomorphic-open-mapping-interior-skipping`.
#[derive(Debug)]
pub(super) struct MarianiSilverWork {
  image: SafeImageView,
  pass_index: usize,
  state: Option<Box<MarianiSilverState>>,
}

impl MarianiSilverWork {
  pub(super) const fn new(image: SafeImageView, pass_index: usize) -> Self {
    Self { image, pass_index, state: None }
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
    let passes = ctx.passes();

    for (pass_index, pass) in passes.iter_from(self.pass_index) {
      let grid_size = pass.grid_size(size);
      let mut state =
        self.state.take().map_or_else(|| MarianiSilverState::new(grid_size), |boxed| *boxed);
      let sampler = PassSampler::new(ctx, &self.image, pass);

      while let Some(rect) = state.rectangles.pop() {
        match state.process_rect(&sampler, rect) {
          Ok(()) => {}
          Err(Interrupt::Cancel) => return StepOutcome::Cancelled,
          Err(Interrupt::Split) => {
            drop(sampler);
            state.rectangles.push(rect);
            let (left, right) = Self::split_active(self.image, pass_index, passes, state);
            return StepOutcome::Split { left, right };
          }
          Err(Interrupt::Yield) => {
            drop(sampler);
            state.rectangles.push(rect);
            return StepOutcome::Yield {
              work: Self { image: self.image, pass_index, state: Some(Box::new(state)) },
            };
          }
        }
      }
    }

    StepOutcome::Complete
  }

  fn split_active(
    image: SafeImageView,
    pass_index: usize,
    passes: PassMask,
    state: MarianiSilverState,
  ) -> (Self, Option<Self>) {
    let ((first_image, first_state), second) = split_active_grid(image, pass_index, passes, state);
    (
      Self { image: first_image, pass_index, state: first_state },
      second.map(|(second_image, second_state)| Self {
        image: second_image,
        pass_index,
        state: second_state,
      }),
    )
  }

  #[cfg(test)]
  pub(super) fn new_seeded_for_test(
    image: SafeImageView,
    pass_index: usize,
    ctx: &TaskContext<'_>,
    steps: usize,
  ) -> Self {
    let size = image.bounds().size;
    let pass = PASSES[pass_index];
    let mut state = MarianiSilverState::new(pass.grid_size(size));
    let sampler = PassSampler::new(ctx, &image, pass);
    for _ in 0..steps {
      let rect = state.rectangles.pop().expect("non-empty rectangles");
      state.process_rect(&sampler, rect).expect("no interrupt");
    }
    drop(sampler);
    Self { image, pass_index, state: Some(Box::new(state)) }
  }
}

#[cfg(test)]
#[path = "mariani_silver_test.rs"]
mod tests;
