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
  assert!(
    inner.size.width > 0
      && inner.size.height > 0
      && inner.origin.x >= outer.origin.x
      && inner.origin.y >= outer.origin.y
      && inner_right <= outer_right
      && inner_bottom <= outer_bottom,
    "cropped sub-rect must be non-empty and within original bounds"
  );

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
mod tests {
  use super::*;

  #[test]
  fn test_split_line_between_vertical_and_horizontal_bounds() {
    let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
    let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
    assert_eq!(
      SplitLine::between_and_union(left, right),
      (
        SplitLine { start: Point::new(10, 0), end: Point::new(10, 10) },
        Rect::new(Point::new(0, 0), Size::new(20, 10))
      )
    );

    let top = Rect::new(Point::new(10, 0), Size::new(10, 5));
    let bottom = Rect::new(Point::new(10, 5), Size::new(10, 5));
    assert_eq!(
      SplitLine::between_and_union(top, bottom),
      (
        SplitLine { start: Point::new(10, 5), end: Point::new(20, 5) },
        Rect::new(Point::new(10, 0), Size::new(10, 10))
      )
    );
  }

  #[test]
  #[should_panic(expected = "split bounds must share an exact vertical or horizontal seam")]
  fn test_split_line_between_rejects_reversed_bounds() {
    let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
    let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
    let _unused = SplitLine::between(right, left);
  }

  #[test]
  fn test_cropped_regions_partitions_outer_minus_inner_without_overlap() {
    let outer = Rect::new(Point::new(4, 6), Size::new(10, 8));
    assert_eq!(cropped_regions(outer, outer), [None, None, None, None]);

    let inner = Rect::new(Point::new(6, 9), Size::new(5, 3));
    let strips: Vec<Rect<u32>> = cropped_regions(outer, inner).into_iter().flatten().collect();
    assert_eq!(
      strips,
      vec![
        Rect::new(Point::new(4, 6), Size::new(10, 3)),
        Rect::new(Point::new(4, 12), Size::new(10, 2)),
        Rect::new(Point::new(4, 9), Size::new(2, 3)),
        Rect::new(Point::new(11, 9), Size::new(3, 3)),
      ]
    );

    let mut coverage = vec![0_u8; usize::try_from(outer.size.area()).expect("area fits")];
    for rect in strips.into_iter().chain(std::iter::once(inner)) {
      for y in rect.origin.y..(rect.origin.y + rect.size.height) {
        for x in rect.origin.x..(rect.origin.x + rect.size.width) {
          let idx = ((y - outer.origin.y) * outer.size.width + (x - outer.origin.x)) as usize;
          coverage[idx] += 1;
        }
      }
    }
    assert!(coverage.into_iter().all(|count| count == 1));
  }

  #[test]
  fn test_frame_state_lifecycle_and_idle_deduplication() {
    let size = Size::new(16, 16);
    let image = Arc::new(SafeImage::new(size));
    let mut state = FrameState::new();
    let mut last_idle = None;

    assert!(state.snapshot(size, &mut last_idle).is_none());

    let left = Rect::new(Point::new(0, 0), Size::new(8, 16));
    let right = Rect::new(Point::new(8, 0), Size::new(8, 16));
    let split = SplitLine::between(left, right);
    let control = Arc::new(TaskControl::new(1_000, true));
    state.start_render(Arc::clone(&image), [Arc::clone(&control)], vec![split]);

    assert!(state.snapshot(Size::new(8, 8), &mut last_idle).is_none());

    let active = state.snapshot(size, &mut last_idle).expect("active snapshot");
    assert_eq!(active.render_id, 1);
    assert_eq!(active.splits, [split]);
    assert_eq!(active.completed, []);

    let cropped_strip = Rect::new(Point::new(0, 0), Size::new(8, 4));
    state.record_split([Arc::clone(&control)], None, [Some(cropped_strip), None, None, None]);
    let active_second =
      state.snapshot(size, &mut last_idle).expect("second active snapshot drains telemetry");
    assert_eq!(active_second.splits, []);
    assert_eq!(active_second.completed, [cropped_strip]);

    state.complete_task([], right);
    let completed =
      state.snapshot(size, &mut last_idle).expect("final idle snapshot after completion");
    assert_eq!(completed.render_id, 1);
    assert_eq!(completed.completed, [right]);
    assert!(state.snapshot(size, &mut last_idle).is_none());

    let mut reconnected_last_idle = None;
    let reconnected = state
      .snapshot(size, &mut reconnected_last_idle)
      .expect("reconnected client receives completed render");
    assert_eq!(reconnected.render_id, 1);
    assert_eq!(reconnected.completed, []);
    assert!(state.snapshot(size, &mut reconnected_last_idle).is_none());

    state.start_render(Arc::clone(&image), [Arc::clone(&control)], vec![split]);
    state.abort_render();
    assert!(state.snapshot(size, &mut reconnected_last_idle).is_none());
  }
}
