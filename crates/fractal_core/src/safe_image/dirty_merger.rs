use crate::geometry::{Point, Rect, Size};

/// 2D scanline-run merger that combines contiguous same-step dirty tiles horizontally and across
/// matching vertical column spans into maximal disjoint pixel rectangles.
pub(super) struct DirtyRectMerger {
  image_size: Size<u32>,
  tile_size: u32,
  active_runs: Vec<TileRun>,
  next_runs: Vec<TileRun>,
  active_row: u32,
  pending: Option<(u32, u32, u32, u8)>,
}

impl DirtyRectMerger {
  pub(super) const fn new(image_size: Size<u32>, tile_size: u32) -> Self {
    assert!(tile_size > 0, "dirty tile size must be non-zero");
    Self {
      image_size,
      tile_size,
      active_runs: Vec::new(),
      next_runs: Vec::new(),
      active_row: 0,
      pending: None,
    }
  }

  pub(super) fn push_tile(
    &mut self,
    tile_column: u32,
    tile_row: u32,
    step: u8,
    visit: &mut impl FnMut(Rect<u32>, u8),
  ) {
    let Some((pending_row, column_start, column_end, pending_step)) = self.pending else {
      self.pending = Some((tile_row, tile_column, tile_column + 1, step));
      return;
    };
    if tile_row == pending_row && tile_column == column_end && step == pending_step {
      self.pending = Some((pending_row, column_start, column_end + 1, pending_step));
      return;
    }
    self.push_row_run(column_start, column_end, pending_row, pending_step);
    if tile_row > pending_row {
      self.commit_row(pending_row, visit);
    }
    self.pending = Some((tile_row, tile_column, tile_column + 1, step));
  }

  pub(super) fn finish(mut self, visit: &mut impl FnMut(Rect<u32>, u8)) {
    if let Some((pending_row, column_start, column_end, pending_step)) = self.pending.take() {
      if self.active_runs.is_empty() && self.next_runs.is_empty() {
        emit_tile_run(
          self.image_size,
          self.tile_size,
          TileRun {
            column_start,
            column_end,
            row_start: pending_row,
            row_end: pending_row + 1,
            step: pending_step,
          },
          visit,
        );
        return;
      }
      self.push_row_run(column_start, column_end, pending_row, pending_step);
      self.commit_row(pending_row, visit);
    }
    for run in self.active_runs {
      emit_tile_run(self.image_size, self.tile_size, run, visit);
    }
  }

  fn push_row_run(&mut self, column_start: u32, column_end: u32, row: u32, step: u8) {
    self.next_runs.push(TileRun {
      column_start,
      column_end,
      row_start: row,
      row_end: row + 1,
      step,
    });
  }

  fn commit_row(&mut self, row: u32, visit: &mut impl FnMut(Rect<u32>, u8)) {
    if !self.active_runs.is_empty() && self.active_row + 1 != row {
      for run in self.active_runs.drain(..) {
        emit_tile_run(self.image_size, self.tile_size, run, visit);
      }
    }

    let mut active_cursor = 0_usize;
    for next in &mut self.next_runs {
      while active_cursor < self.active_runs.len()
        && self.active_runs[active_cursor].column_start < next.column_start
      {
        emit_tile_run(self.image_size, self.tile_size, self.active_runs[active_cursor], visit);
        active_cursor += 1;
      }
      if active_cursor < self.active_runs.len() {
        let active = self.active_runs[active_cursor];
        if active.column_start == next.column_start
          && active.column_end == next.column_end
          && active.step == next.step
        {
          next.row_start = active.row_start;
          active_cursor += 1;
        }
      }
    }
    for &run in &self.active_runs[active_cursor..] {
      emit_tile_run(self.image_size, self.tile_size, run, visit);
    }

    self.active_runs.clear();
    std::mem::swap(&mut self.active_runs, &mut self.next_runs);
    self.active_row = row;
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TileRun {
  column_start: u32,
  column_end: u32,
  row_start: u32,
  row_end: u32,
  step: u8,
}

fn emit_tile_run(
  image_size: Size<u32>,
  tile_size: u32,
  run: TileRun,
  visit: &mut impl FnMut(Rect<u32>, u8),
) {
  let x = run.column_start * tile_size;
  let y = run.row_start * tile_size;
  let end_x = run.column_end.saturating_mul(tile_size).min(image_size.width);
  let end_y = run.row_end.saturating_mul(tile_size).min(image_size.height);
  visit(Rect::new(Point::new(x, y), Size::new(end_x - x, end_y - y)), run.step);
}

#[cfg(test)]
#[path = "dirty_merger_test.rs"]
mod tests;
