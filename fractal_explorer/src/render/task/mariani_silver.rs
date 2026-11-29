use std::sync::Arc;

use super::super::config::RenderConfig;
use super::super::pass::PASSES;
use super::grid::{count_grid_remaining_samples, slice_grid, split_active_grid};
use super::sampler::{PassSampler, TaskControl, interrupt};
use super::{RenderResult, RenderWork};
use crate::cartesian_space::{CartesianSpace, Point, Rect, Size};
use crate::safe_image::SafeImageView;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MarianiCell {
  Escaped,
  Trapped,
  Unvisited,
}

#[derive(Debug)]
struct MarianiSilverState {
  grid_size: Size<u32>,
  cells: Vec<MarianiCell>,
  rectangles: Vec<Rect<u32>>,
}

impl MarianiSilverState {
  fn new(grid_size: Size<u32>) -> Self {
    let cell_count = usize::try_from(grid_size.area()).expect("grid area fits in usize");
    Self {
      grid_size,
      cells: vec![MarianiCell::Unvisited; cell_count],
      rectangles: vec![Rect::new(Point::new(0, 0), grid_size)],
    }
  }

  fn pending_cells(&self) -> u64 {
    self.cells.iter().filter(|&&cell| cell == MarianiCell::Unvisited).count() as u64
  }

  fn active_bounds(&self) -> Rect<u32> {
    let first = self.rectangles.first().expect("interrupted mariani-silver state must have pending rectangles");
    let (mut min_x, mut min_y) = (first.origin.x, first.origin.y);
    let (mut max_x, mut max_y) = (first.origin.x + first.size.width, first.origin.y + first.size.height);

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
    let cells = slice_grid(&self.cells, self.grid_size.width, sub_rect);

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
        (start_x < end_x && start_y < end_y)
          .then(|| Rect::new(Point::new(start_x - ox, start_y - oy), Size::new(end_x - start_x, end_y - start_y)))
      })
      .collect();

    Self { grid_size: size, cells, rectangles }
  }

  fn process_rect(&mut self, sampler: &PassSampler<'_>, rect: Rect<u32>) -> Result<(), u8> {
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

  fn evaluate_all_cells(&mut self, sampler: &PassSampler<'_>, rect: Rect<u32>) -> Result<(), u8> {
    let Rect { origin: Point { x, y }, size: Size { width, height } } = rect;
    for cy in y..(y + height) {
      for cx in x..(x + width) {
        let _ = self.inspect_cell(sampler, Point::new(cx, cy))?;
      }
    }
    Ok(())
  }

  fn is_perimeter_trapped(&mut self, sampler: &PassSampler<'_>, rect: Rect<u32>) -> Result<bool, u8> {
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
    let stride = self.grid_size.width as usize;
    let inner_start = x as usize + 1;
    let inner_end = (x + width - 1) as usize;

    for cy in (y + 1)..(y + height - 1) {
      let row_offset = (cy as usize) * stride;
      self.cells[row_offset + inner_start..row_offset + inner_end].fill(MarianiCell::Trapped);
    }

    sampler.fill_trapped_interior(Rect::new(Point::new(x + 1, y + 1), Size::new(width - 2, height - 2)));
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

  fn inspect_cell(&mut self, sampler: &PassSampler<'_>, cell: Point<u32>) -> Result<bool, u8> {
    let idx = (cell.y as usize) * (self.grid_size.width as usize) + (cell.x as usize);
    match self.cells[idx] {
      MarianiCell::Escaped => Ok(true),
      MarianiCell::Trapped => Ok(false),
      MarianiCell::Unvisited => {
        let escaped = sampler.evaluate_grid_cell(cell)?;
        self.cells[idx] = if escaped { MarianiCell::Escaped } else { MarianiCell::Trapped };
        Ok(escaped)
      }
    }
  }
}

#[derive(Debug)]
pub struct MarianiSilverWork {
  image: SafeImageView,
  pass_index: usize,
  state: Option<Box<MarianiSilverState>>,
}

impl MarianiSilverWork {
  pub const fn new(image: SafeImageView, pass_index: usize) -> Self {
    Self { image, pass_index, state: None }
  }

  pub const fn image(&self) -> &SafeImageView {
    &self.image
  }

  pub fn count_remaining_samples(&self) -> u64 {
    count_grid_remaining_samples(
      self.image.bounds().size,
      self.pass_index,
      self.state.as_deref(),
      MarianiSilverState::pending_cells,
    )
  }

  fn split_active(image: SafeImageView, pass_index: usize, state: MarianiSilverState) -> (Self, Option<Self>) {
    let ((first_image, first_state), second) = split_active_grid(
      image,
      pass_index,
      state,
      |s| s.grid_size,
      MarianiSilverState::active_bounds,
      MarianiSilverState::slice,
    );
    (
      Self { image: first_image, pass_index, state: first_state },
      second.map(|(second_image, second_state)| Self { image: second_image, pass_index, state: second_state }),
    )
  }
}

#[derive(Debug)]
pub struct MarianiSilverTask {
  pub config: RenderConfig,
  pub work: MarianiSilverWork,
  pub cartesian_space: CartesianSpace,
  pub control: Arc<TaskControl>,
}

impl MarianiSilverTask {
  pub fn run(mut self) -> RenderResult {
    let size = self.work.image.bounds().size;

    for (pass_index, &pass) in PASSES.iter().enumerate().skip(self.work.pass_index) {
      let grid_size = Size::new(size.width.div_ceil(pass.step), size.height.div_ceil(pass.step));
      let mut state = if pass_index == self.work.pass_index {
        self.work.state.take().map_or_else(|| MarianiSilverState::new(grid_size), |boxed| *boxed)
      } else {
        MarianiSilverState::new(grid_size)
      };

      let sampler = PassSampler::new(&self.config, self.cartesian_space, &self.control, &self.work.image, pass);

      while let Some(rect) = state.rectangles.pop() {
        if let Err(flag) = state.process_rect(&sampler, rect) {
          if flag == interrupt::CANCEL {
            return RenderResult::Cancelled;
          }
          state.rectangles.push(rect);
          let (left_work, right_work) = MarianiSilverWork::split_active(self.work.image, pass_index, state);
          return RenderResult::split(
            RenderWork::MarianiSilver { work: left_work },
            right_work.map(|work| RenderWork::MarianiSilver { work }),
          );
        }
      }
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
  fn test_mariani_silver_matches_scanline_across_fractals_and_black_palette() {
    let mut config = RenderConfig::new(1);
    config.max_iterations = 64;
    config.palette = Arc::new(Palette::new(&[
      ColorStep { color: Rgb::new(0, 0, 0), steps: 4 },
      ColorStep { color: Rgb::new(40, 180, 240), steps: 8 },
    ]));

    for (size, bounds, fractal) in [
      (Size::new(29, 23), Rect::new(Point::new(-2.0, -1.5), Size::new(3.0, 3.0)), Fractal::Mandelbrot),
      (
        Size::new(21, 27),
        Rect::new(Point::new(-1.6, -1.6), Size::new(3.2, 3.2)),
        Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } },
      ),
      (Size::new(16, 16), Rect::new(Point::new(-0.2, -0.2), Size::new(0.4, 0.4)), Fractal::Mandelbrot),
    ] {
      config.fractal = fractal;
      let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
      let actual = render_complete_with_strategy(size, bounds, &config, RenderStrategy::MarianiSilver);
      assert_eq!(actual, expected);
    }
  }

  #[test]
  fn test_mariani_silver_mid_pass_splits_and_final_pass_crop_preserve_exact_pixels() {
    let mut config = RenderConfig::new(4);
    config.max_iterations = 48;
    let size = Size::new(20, 14);
    let bounds = Rect::new(Point::new(-1.8, -1.2), Size::new(2.6, 2.4));
    let expected = render_complete_with_strategy(size, bounds, &config, RenderStrategy::Scanline);
    let cartesian_space = CartesianSpace::new(size, bounds);

    let coarse_image = Arc::new(SafeImage::new(size));
    run_with_forced_splits(
      &config,
      cartesian_space,
      RenderWork::MarianiSilver { work: MarianiSilverWork::new(coarse_image.as_view(), 1) },
    );
    assert_eq!(coarse_image.pixels().collect::<Vec<_>>(), expected);

    let final_image = Arc::new(SafeImage::new(size));
    let view = final_image.as_view();
    let mut partial_state = MarianiSilverState::new(size);
    let sampler_control = TaskControl::new(u64::MAX, true);
    let sampler = PassSampler::new(&config, cartesian_space, &sampler_control, &view, PASSES[FINAL_PASS_INDEX]);
    for _ in 0..3 {
      let rect = partial_state.rectangles.pop().expect("non-empty rectangles");
      partial_state.process_rect(&sampler, rect).expect("no interrupt");
    }

    let final_work = MarianiSilverWork { image: view, pass_index: FINAL_PASS_INDEX, state: Some(Box::new(partial_state)) };
    run_with_forced_splits(&config, cartesian_space, RenderWork::MarianiSilver { work: final_work });
    assert_eq!(final_image.pixels().collect::<Vec<_>>(), expected);
  }
}
