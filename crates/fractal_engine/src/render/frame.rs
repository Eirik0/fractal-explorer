use std::sync::Arc;

use fractal_core::{Point, Rect, SafeImage, Size, TaskControl};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SplitLine {
  start: Point<u32>,
  end: Point<u32>,
}

impl SplitLine {
  #[must_use]
  pub const fn between(first: Rect<u32>, second: Rect<u32>) -> Self {
    let first_end =
      Point::new(first.origin.x + first.size.width, first.origin.y + first.size.height);

    let is_vertical_seam = first_end.x == second.origin.x
      && first.origin.y == second.origin.y
      && first.size.height == second.size.height;
    let is_horizontal_seam = first_end.y == second.origin.y
      && first.origin.x == second.origin.x
      && first.size.width == second.size.width;
    assert!(
      is_vertical_seam || is_horizontal_seam,
      "split bounds must share an exact vertical or horizontal seam"
    );

    Self { start: second.origin, end: first_end }
  }

  #[must_use]
  pub const fn start(self) -> Point<u32> {
    self.start
  }

  #[must_use]
  pub const fn end(self) -> Point<u32> {
    self.end
  }

  pub(super) const fn between_and_union(first: Rect<u32>, second: Rect<u32>) -> (Self, Rect<u32>) {
    let seam = Self::between(first, second);
    let combined = Rect::new(
      first.origin,
      Size::new(
        (second.origin.x + second.size.width) - first.origin.x,
        (second.origin.y + second.size.height) - first.origin.y,
      ),
    );
    (seam, combined)
  }
}

#[derive(Clone, Debug)]
pub struct FrameSnapshot {
  pub render_id: u32,
  pub image: Arc<SafeImage>,
  pub cursors: Vec<Point<u32>>,
  pub splits: Vec<SplitLine>,
  pub completed: Vec<Rect<u32>>,
}

#[derive(Debug, Default)]
pub struct FrameState {
  image: Option<Arc<SafeImage>>,
  render_id: u32,
  active_controls: Vec<Arc<TaskControl>>,
  pending_splits: Vec<SplitLine>,
  pending_completed: Vec<Rect<u32>>,
}

impl FrameState {
  #[must_use]
  pub const fn new() -> Self {
    Self {
      image: None,
      render_id: 0,
      active_controls: Vec::new(),
      pending_splits: Vec::new(),
      pending_completed: Vec::new(),
    }
  }

  pub fn snapshot(
    &mut self,
    expected_size: Size<u32>,
    last_idle_render_id: &mut Option<u32>,
  ) -> Option<FrameSnapshot> {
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
    let cursors =
      self.active_controls.iter().filter_map(|control| control.current_pixel()).collect();
    let splits = std::mem::take(&mut self.pending_splits);
    let completed = std::mem::take(&mut self.pending_completed);
    Some(FrameSnapshot { render_id: self.render_id, image, cursors, splits, completed })
  }

  pub(super) fn start_render<I>(
    &mut self,
    image: Arc<SafeImage>,
    controls: I,
    initial_splits: Vec<SplitLine>,
  ) where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.image = Some(image);
    self.render_id = self.render_id.wrapping_add(1);
    self.refresh_controls(controls);
    assert!(!self.active_controls.is_empty(), "render must start with at least one active task");
    self.pending_splits = initial_splits;
    self.pending_completed.clear();
  }

  pub(super) fn record_split<I>(
    &mut self,
    controls: I,
    split: Option<SplitLine>,
    cropped: [Option<Rect<u32>>; 4],
  ) where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.refresh_controls(controls);
    self.pending_splits.extend(split);
    self.pending_completed.extend(cropped.into_iter().flatten());
  }

  pub(super) fn complete_task<I>(&mut self, controls: I, completed: Rect<u32>)
  where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.refresh_controls(controls);
    self.pending_completed.push(completed);
  }

  pub(super) fn refresh_controls<I>(&mut self, controls: I)
  where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.active_controls.clear();
    self.active_controls.extend(controls);
  }

  pub(super) fn abort_render(&mut self) {
    self.image = None;
    self.active_controls.clear();
    self.pending_splits.clear();
    self.pending_completed.clear();
  }
}

/// Decomposes `outer \ inner` into up to four disjoint non-empty rectangles (top, bottom, left,
/// right).
pub(super) const fn cropped_regions(outer: Rect<u32>, inner: Rect<u32>) -> [Option<Rect<u32>>; 4] {
  let outer_right = outer.origin.x + outer.size.width;
  let outer_bottom = outer.origin.y + outer.size.height;
  let inner_right = inner.origin.x + inner.size.width;
  let inner_bottom = inner.origin.y + inner.size.height;
  assert!(inner.size.width > 0, "cropped sub-rect width must be non-zero");
  assert!(inner.size.height > 0, "cropped sub-rect height must be non-zero");
  assert!(inner.origin.x >= outer.origin.x, "cropped sub-rect left edge must lie within outer");
  assert!(inner.origin.y >= outer.origin.y, "cropped sub-rect top edge must lie within outer");
  assert!(inner_right <= outer_right, "cropped sub-rect right edge must lie within outer");
  assert!(inner_bottom <= outer_bottom, "cropped sub-rect bottom edge must lie within outer");

  let top = if inner.origin.y > outer.origin.y {
    Some(Rect::new(outer.origin, Size::new(outer.size.width, inner.origin.y - outer.origin.y)))
  } else {
    None
  };
  let bottom = if outer_bottom > inner_bottom {
    Some(Rect::new(
      Point::new(outer.origin.x, inner_bottom),
      Size::new(outer.size.width, outer_bottom - inner_bottom),
    ))
  } else {
    None
  };
  let left = if inner.origin.x > outer.origin.x {
    Some(Rect::new(
      Point::new(outer.origin.x, inner.origin.y),
      Size::new(inner.origin.x - outer.origin.x, inner.size.height),
    ))
  } else {
    None
  };
  let right = if outer_right > inner_right {
    Some(Rect::new(
      Point::new(inner_right, inner.origin.y),
      Size::new(outer_right - inner_right, inner.size.height),
    ))
  } else {
    None
  };

  [top, bottom, left, right]
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<SplitLine>();
  assert_send_sync::<FrameSnapshot>();
  assert_send_sync::<FrameState>();
};

#[cfg(test)]
#[path = "frame_test.rs"]
mod tests;
