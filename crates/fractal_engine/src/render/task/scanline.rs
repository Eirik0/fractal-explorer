use fractal_core::{DIRTY_TILE_SIZE, Interrupt, Point, SafeImageView};

use super::super::pass::{PASSES, PassMask};
use super::context::{StepOutcome, TaskContext};
use super::sampler::PassSampler;

#[derive(Debug)]
pub(super) struct ScanlineWork {
  image: SafeImageView,
  start: Point<u32>,
  pass_index: usize,
}

impl ScanlineWork {
  pub(super) const fn new(image: SafeImageView, start: Point<u32>, pass_index: usize) -> Self {
    Self { image, start, pass_index }
  }

  pub(super) const fn image(&self) -> &SafeImageView {
    &self.image
  }

  pub(super) const fn pass_index(&self) -> usize {
    self.pass_index
  }

  pub(super) fn count_remaining_samples(&self, passes: PassMask) -> u64 {
    let size = self.image.bounds().size;
    PASSES[self.pass_index].samples_remaining(self.start, size)
      + passes
        .iter_after(self.pass_index)
        .map(|(_, p)| p.samples_remaining(Point::new(0, 0), size))
        .sum::<u64>()
  }

  pub(super) fn run(self, context: &TaskContext<'_>) -> StepOutcome<Self> {
    let passes = context.passes();
    for (pass_index, pass) in passes.iter_from(self.pass_index) {
      let sampler = PassSampler::new(context, &self.image, pass_index, pass);
      let start = if pass_index == self.pass_index { self.start } else { Point::new(0, 0) };
      let pass_result = self.run_pass(&sampler, pass.step, pass.samples == 1, start);
      drop(sampler);
      if let Err((interrupt, current_pixel)) = pass_result {
        return match interrupt {
          Interrupt::Cancel => StepOutcome::Cancelled,
          Interrupt::Split => {
            let (left, right) = Self::new(self.image, current_pixel, pass_index).split(passes);
            StepOutcome::Split { left, right }
          }
          Interrupt::Yield => {
            StepOutcome::Yield { work: Self::new(self.image, current_pixel, pass_index) }
          }
        };
      }
    }

    StepOutcome::Complete
  }

  fn run_pass(
    &self,
    sampler: &PassSampler<'_>,
    step: u32,
    single_sample: bool,
    start: Point<u32>,
  ) -> Result<(), (Interrupt, Point<u32>)> {
    let size = self.image.bounds().size;
    let step_usize = step as usize;
    let batch_limit = size.width.saturating_sub(step.saturating_mul(3));
    let batch_stride = step.saturating_mul(4);

    for y in (start.y..size.height).step_by(step_usize) {
      let row = sampler.prepare_row(y);
      let mut x = if y == start.y { start.x } else { 0 };
      if single_sample {
        while x < batch_limit {
          let view_pixel = Point::new(x, y);
          if let Err(interrupt) = sampler.sample_row_4(view_pixel, row) {
            return Err((interrupt, view_pixel));
          }
          x += batch_stride;
        }
      }
      while x < size.width {
        let view_pixel = Point::new(x, y);
        if let Err(interrupt) = sampler.sample_row_pixel(view_pixel, row) {
          return Err((interrupt, view_pixel));
        }
        x += step;
      }
    }

    Ok(())
  }

  fn split(mut self, passes: PassMask) -> (Self, Option<Self>) {
    let step = PASSES[self.pass_index].step;
    let align = if step > 1 { DIRTY_TILE_SIZE } else { 1 };

    if self.pass_index == passes.last_pass() {
      let trim_y = (self.start.y / align) * align;
      if trim_y != 0 {
        self.image = self.image.discard_top_rows(trim_y);
        self.start.y -= trim_y;
      }
      if self.image.bounds().size.height <= align
        && self.start.y.saturating_add(step) >= self.image.bounds().size.height
      {
        let trim_x = (self.start.x / align) * align;
        if trim_x != 0 {
          self.image = self.image.discard_left_columns(trim_x);
          self.start.x -= trim_x;
        }
      }
    }

    if !self.image.can_split_aligned(align) {
      return (self, None);
    }

    let (left, right) = if self.image.is_landscape() {
      self.split_vertically(passes, align)
    } else {
      self.split_horizontally(passes, align)
    };
    (left, Some(right))
  }

  fn split_vertically(self, passes: PassMask, align: u32) -> (Self, Self) {
    let Self { image, start: Point { x, y }, pass_index } = self;
    let step = PASSES[pass_index].step;
    let (left, right) = image.split_vertically_aligned(align);
    let width = left.bounds().size.width;
    let height = left.bounds().size.height;

    if x < width {
      (
        Self::new(left, Point::new(x, y), pass_index),
        Self::new(right, Point::new(0, y), pass_index),
      )
    } else {
      let next_y = y.saturating_add(step);
      let left_work = if next_y < height {
        Self::new(left, Point::new(0, next_y), pass_index)
      } else {
        let next_pass =
          passes.next_pass(pass_index).expect("final pass trims completed prefix before splitting");
        Self::new(left, Point::new(0, 0), next_pass)
      };
      (left_work, Self::new(right, Point::new(x - width, y), pass_index))
    }
  }

  fn split_horizontally(self, passes: PassMask, align: u32) -> (Self, Self) {
    let Self { image, start: Point { x, y }, pass_index } = self;
    let (top, bottom) = image.split_horizontally_aligned(align);
    let height = top.bounds().size.height;

    if y < height {
      (
        Self::new(top, Point::new(x, y), pass_index),
        Self::new(bottom, Point::new(0, 0), pass_index),
      )
    } else {
      let next_pass =
        passes.next_pass(pass_index).expect("final pass trims completed prefix before splitting");
      (
        Self::new(top, Point::new(0, 0), next_pass),
        Self::new(bottom, Point::new(x, y - height), pass_index),
      )
    }
  }
}

#[cfg(test)]
#[path = "scanline_test.rs"]
mod tests;
