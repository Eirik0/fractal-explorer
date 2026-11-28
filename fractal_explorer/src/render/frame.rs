use std::sync::Arc;

use super::task::TaskControl;
use crate::cartesian_space::{Point, Rect};
use crate::safe_image::SafeImage;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SplitLine {
  start: Point<u32>,
  end: Point<u32>,
}

impl SplitLine {
  pub const fn between(first: Rect<u32>, second: Rect<u32>) -> Self {
    let first_end = Point::new(first.origin.x + first.size.width, first.origin.y + first.size.height);

    let is_vertical_seam =
      first_end.x == second.origin.x && first.origin.y == second.origin.y && first.size.height == second.size.height;
    let is_horizontal_seam =
      first_end.y == second.origin.y && first.origin.x == second.origin.x && first.size.width == second.size.width;
    assert!(is_vertical_seam || is_horizontal_seam, "split bounds must share an exact vertical or horizontal seam");

    Self { start: second.origin, end: first_end }
  }

  pub const fn start(self) -> Point<u32> {
    self.start
  }

  pub const fn end(self) -> Point<u32> {
    self.end
  }
}

#[derive(Clone, Debug)]
pub struct FrameSnapshot {
  pub render_id: u32,
  pub image: Arc<SafeImage>,
  pub cursors: Vec<Point<u32>>,
  pub splits: Vec<SplitLine>,
}

#[derive(Debug)]
pub struct FrameState {
  image: Arc<SafeImage>,
  render_id: u32,
  idle_generation: u64,
  active_controls: Vec<Arc<TaskControl>>,
  pending_splits: Vec<SplitLine>,
}

impl FrameState {
  pub const fn new(image: Arc<SafeImage>) -> Self {
    Self { image, render_id: 0, idle_generation: 0, active_controls: Vec::new(), pending_splits: Vec::new() }
  }

  pub fn image(&self) -> Arc<SafeImage> {
    Arc::clone(&self.image)
  }

  pub fn start_render<I>(&mut self, image: Arc<SafeImage>, controls: I, initial_splits: Vec<SplitLine>)
  where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.image = image;
    self.render_id = self.render_id.wrapping_add(1);
    self.active_controls.clear();
    self.active_controls.extend(controls);
    assert!(!self.active_controls.is_empty(), "render must start with at least one active task");
    self.pending_splits = initial_splits;
  }

  pub fn record_split<I>(&mut self, controls: I, split: Option<SplitLine>)
  where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.active_controls.clear();
    self.active_controls.extend(controls);
    self.pending_splits.extend(split);
  }

  pub fn complete_task<I>(&mut self, controls: I)
  where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    let was_active = !self.active_controls.is_empty();
    self.active_controls.clear();
    self.active_controls.extend(controls);
    if was_active && self.active_controls.is_empty() {
      self.idle_generation += 1;
    }
  }

  pub fn pause(&mut self, image: Arc<SafeImage>) {
    self.image = image;
    self.active_controls.clear();
    self.pending_splits.clear();
    self.idle_generation += 1;
  }

  pub const fn notify_idle(&mut self) {
    if self.active_controls.is_empty() {
      self.idle_generation += 1;
    }
  }

  pub fn snapshot(&mut self, last_idle_generation: &mut u64) -> Option<FrameSnapshot> {
    if self.active_controls.is_empty() {
      if self.idle_generation == *last_idle_generation {
        return None;
      }
      *last_idle_generation = self.idle_generation;
    }

    let cursors = self.active_controls.iter().filter_map(|control| control.current_pixel()).collect();
    let splits = std::mem::take(&mut self.pending_splits);
    Some(FrameSnapshot { render_id: self.render_id, image: Arc::clone(&self.image), cursors, splits })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cartesian_space::Size;

  #[test]
  fn test_split_line_between_vertical_and_horizontal_bounds() {
    let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
    let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
    assert_eq!(SplitLine::between(left, right), SplitLine { start: Point::new(10, 0), end: Point::new(10, 10) });

    let top = Rect::new(Point::new(10, 0), Size::new(10, 5));
    let bottom = Rect::new(Point::new(10, 5), Size::new(10, 5));
    assert_eq!(SplitLine::between(top, bottom), SplitLine { start: Point::new(10, 5), end: Point::new(20, 5) });
  }

  #[test]
  #[should_panic(expected = "split bounds must share an exact vertical or horizontal seam")]
  fn test_split_line_between_rejects_reversed_bounds() {
    let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
    let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
    let _ = SplitLine::between(right, left);
  }

  #[test]
  fn test_frame_state_lifecycle_and_idle_deduplication() {
    let image = Arc::new(SafeImage::new(Size::new(16, 16)));
    let mut state = FrameState::new(Arc::clone(&image));
    let mut last_idle = u64::MAX;

    let initial = state.snapshot(&mut last_idle).expect("initial idle snapshot");
    assert_eq!(initial.render_id, 0);
    assert!(state.snapshot(&mut last_idle).is_none());

    let split =
      SplitLine::between(Rect::new(Point::new(0, 0), Size::new(8, 16)), Rect::new(Point::new(8, 0), Size::new(8, 16)));
    let control = Arc::new(TaskControl::new(1_000, true));
    state.start_render(Arc::clone(&image), [Arc::clone(&control)], vec![split]);

    let active = state.snapshot(&mut last_idle).expect("active snapshot");
    assert_eq!(active.render_id, 1);
    assert_eq!(active.splits, [split]);

    let active_second = state.snapshot(&mut last_idle).expect("second active snapshot drains splits");
    assert_eq!(active_second.splits, []);

    state.complete_task([]);
    let completed = state.snapshot(&mut last_idle).expect("final idle snapshot after completion");
    assert_eq!(completed.render_id, 1);
    assert!(state.snapshot(&mut last_idle).is_none());
  }
}
