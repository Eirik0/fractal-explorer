use std::sync::Arc;

use super::task::TaskControl;
use crate::cartesian_space::{Point, Rect, Size};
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
  image: Option<Arc<SafeImage>>,
  render_id: u32,
  active_controls: Vec<Arc<TaskControl>>,
  pending_splits: Vec<SplitLine>,
}

impl FrameState {
  pub const fn new() -> Self {
    Self { image: None, render_id: 0, active_controls: Vec::new(), pending_splits: Vec::new() }
  }

  pub fn start_render<I>(&mut self, image: Arc<SafeImage>, controls: I, initial_splits: Vec<SplitLine>)
  where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.image = Some(image);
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
    self.active_controls.clear();
    self.active_controls.extend(controls);
  }

  pub fn abort_render(&mut self) {
    self.image = None;
    self.active_controls.clear();
    self.pending_splits.clear();
  }

  pub fn snapshot(&mut self, expected_size: Size<u32>, last_idle_render_id: &mut Option<u32>) -> Option<FrameSnapshot> {
    let image = self.image.as_ref()?;
    if image.size() != expected_size {
      return None;
    }

    if self.active_controls.is_empty() {
      if *last_idle_render_id == Some(self.render_id) {
        return None;
      }
      *last_idle_render_id = Some(self.render_id);
    } else {
      *last_idle_render_id = None;
    }

    let image = Arc::clone(image);
    let cursors = self.active_controls.iter().filter_map(|control| control.current_pixel()).collect();
    let splits = std::mem::take(&mut self.pending_splits);
    Some(FrameSnapshot { render_id: self.render_id, image, cursors, splits })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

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
    let size = Size::new(16, 16);
    let image = Arc::new(SafeImage::new(size));
    let mut state = FrameState::new();
    let mut last_idle = None;

    assert!(state.snapshot(size, &mut last_idle).is_none());

    let split =
      SplitLine::between(Rect::new(Point::new(0, 0), Size::new(8, 16)), Rect::new(Point::new(8, 0), Size::new(8, 16)));
    let control = Arc::new(TaskControl::new(1_000, true));
    state.start_render(Arc::clone(&image), [Arc::clone(&control)], vec![split]);

    assert!(state.snapshot(Size::new(8, 8), &mut last_idle).is_none());

    let active = state.snapshot(size, &mut last_idle).expect("active snapshot");
    assert_eq!(active.render_id, 1);
    assert_eq!(active.splits, [split]);

    let active_second = state.snapshot(size, &mut last_idle).expect("second active snapshot drains splits");
    assert_eq!(active_second.splits, []);

    state.complete_task([]);
    let completed = state.snapshot(size, &mut last_idle).expect("final idle snapshot after completion");
    assert_eq!(completed.render_id, 1);
    assert!(state.snapshot(size, &mut last_idle).is_none());

    let mut reconnected_last_idle = None;
    let reconnected = state.snapshot(size, &mut reconnected_last_idle).expect("reconnected client receives completed render");
    assert_eq!(reconnected.render_id, 1);
    assert!(state.snapshot(size, &mut reconnected_last_idle).is_none());

    state.start_render(Arc::clone(&image), [Arc::clone(&control)], vec![split]);
    state.abort_render();
    assert!(state.snapshot(size, &mut reconnected_last_idle).is_none());
  }
}
