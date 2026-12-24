use std::sync::Arc;

use fractal_core::{Point, Rect, SafeImage, Size, TaskControl, ViewportPose};

use super::pass::PassMask;

/// Snapshot of one currently executing worker's attribution, task generation, region, and cursor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActiveWorker {
  pub worker_id: u32,
  pub pass_index: u32,
  pub task_id: u32,
  pub bounds: Rect<u32>,
  pub cursor: Option<Point<u32>>,
}

/// Thread- and pass-attributed rectangle emitted for split subdivisions and completed regions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OverlayRect {
  pub worker_id: u32,
  pub pass_index: u32,
  pub bounds: Rect<u32>,
}

impl OverlayRect {
  #[must_use]
  pub const fn new(worker_id: u32, pass_index: u32, bounds: Rect<u32>) -> Self {
    Self { worker_id, pass_index, bounds }
  }
}

/// Immutable per-frame payload ready for lock-free single-copy binary encoding directly from
/// `image`.
#[derive(Clone, Debug)]
pub struct FrameUpdate {
  pub render_id: u32,
  pub acknowledged_seq: u32,
  pub pass_index: u32,
  pub completed_passes: u32,
  pub enabled_passes: u32,
  pub viewport_pose: ViewportPose,
  pub image: Arc<SafeImage>,
  pub workers: Vec<ActiveWorker>,
  pub splits: Vec<OverlayRect>,
  pub completed: Vec<OverlayRect>,
  pub tiles: Vec<Rect<u32>>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum FrameWatermarkState {
  #[default]
  Empty,
  Idle {
    render_id: u32,
    acknowledged_seq: u32,
  },
  Active {
    render_id: u32,
    acknowledged_seq: u32,
    pass_index: u32,
  },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct FrameWatermark {
  state: FrameWatermarkState,
  active_workers: Vec<ActiveWorker>,
}

impl FrameWatermark {
  const fn new() -> Self {
    Self { state: FrameWatermarkState::Empty, active_workers: Vec::new() }
  }

  fn matches_idle(&self, render_id: u32, acknowledged_seq: u32) -> bool {
    self.state == FrameWatermarkState::Idle { render_id, acknowledged_seq }
  }

  fn record_idle(&mut self, render_id: u32, acknowledged_seq: u32) {
    self.state = FrameWatermarkState::Idle { render_id, acknowledged_seq };
    self.active_workers.clear();
  }

  fn matches_active(
    &self,
    render_id: u32,
    acknowledged_seq: u32,
    pass_index: u32,
    workers: &[ActiveWorker],
  ) -> bool {
    self.state == FrameWatermarkState::Active { render_id, acknowledged_seq, pass_index }
      && self.active_workers == workers
  }

  fn record_active(
    &mut self,
    render_id: u32,
    acknowledged_seq: u32,
    pass_index: u32,
    workers: &[ActiveWorker],
  ) {
    self.state = FrameWatermarkState::Active { render_id, acknowledged_seq, pass_index };
    self.active_workers.clear();
    self.active_workers.extend_from_slice(workers);
  }
}

/// Consumer-owned stream cursor tracking duplicate-poll watermarks across [`FrameState`] drains.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FrameCursor {
  watermark: FrameWatermark,
}

impl FrameCursor {
  #[must_use]
  pub const fn new() -> Self {
    Self { watermark: FrameWatermark::new() }
  }

  /// Drains `SafeImage`'s compact dirty-tile bitmask (`<= 1 KiB`) and ephemeral overlay events
  /// (`splits`, `completed`) and captures frame metadata + `Arc<SafeImage>` without reading pixel
  /// payloads, keeping multi-megabyte pixel copies lock-free outside the producer mutex.
  #[must_use]
  pub fn poll(&mut self, state: &mut FrameState, expected_size: Size<u32>) -> Option<FrameUpdate> {
    let image = state.image.as_ref()?;
    if image.size() != expected_size {
      return None;
    }

    let enabled_passes = u32::from(state.passes.bits());
    let (pass_index, completed_passes, workers, render_active) = if state.active_workers.is_empty()
    {
      if self.watermark.matches_idle(state.render_id, state.acknowledged_seq) {
        return None;
      }
      let final_pass = u32::try_from(state.passes.last_pass()).expect("pass index fits in u32");
      (final_pass, enabled_passes, Vec::new(), false)
    } else {
      let mut min_pass = u8::MAX;
      let mut active_workers = Vec::with_capacity(state.active_workers.len());
      for entry in &state.active_workers {
        let current_pass = entry.control.current_pass();
        min_pass = min_pass.min(current_pass);
        active_workers.push(ActiveWorker {
          worker_id: entry.worker_id,
          pass_index: u32::from(current_pass),
          task_id: entry.task_id,
          bounds: entry.bounds,
          cursor: entry.control.current_pixel(),
        });
      }
      let active_pass = u32::from(min_pass);
      let completed = enabled_passes & ((1_u32 << active_pass) - 1);
      (active_pass, completed, active_workers, true)
    };

    // Hold initial publication while any worker is still on a coarse first pass (`step > 1`) so
    // dirty tiles and initial splits stay accumulated until 100% of the viewport reflects the new
    // pose coherently.
    if render_active && completed_passes == 0 && state.passes.starts_with_coarse_pass() {
      return None;
    }

    let mut tiles = Vec::new();
    image.drain_dirty_tiles(|rect| tiles.push(rect));

    if render_active
      && tiles.is_empty()
      && self.watermark.matches_active(
        state.render_id,
        state.acknowledged_seq,
        pass_index,
        &workers,
      )
    {
      assert!(
        state.splits.is_empty(),
        "unsent split overlays cannot coexist with an unchanged active watermark"
      );
      assert!(
        state.completed.is_empty(),
        "unsent completion overlays cannot coexist with an unchanged active watermark"
      );
      return None;
    }

    let image = Arc::clone(image);
    if render_active {
      self.watermark.record_active(state.render_id, state.acknowledged_seq, pass_index, &workers);
    } else {
      self.watermark.record_idle(state.render_id, state.acknowledged_seq);
    }

    Some(FrameUpdate {
      render_id: state.render_id,
      acknowledged_seq: state.acknowledged_seq,
      pass_index,
      completed_passes,
      enabled_passes,
      viewport_pose: state.viewport_pose,
      image,
      workers,
      splits: std::mem::take(&mut state.splits),
      completed: std::mem::take(&mut state.completed),
      tiles,
    })
  }
}

#[derive(Debug)]
pub(super) struct ActiveWorkerEntry {
  pub(super) worker_id: u32,
  pub(super) task_id: u32,
  pub(super) bounds: Rect<u32>,
  pub(super) control: Arc<TaskControl>,
}

#[derive(Debug)]
pub(super) struct RenderStart {
  pub(super) image: Arc<SafeImage>,
  pub(super) acknowledged_seq: u32,
  pub(super) passes: PassMask,
  pub(super) viewport_pose: ViewportPose,
}

/// Producer-owned render telemetry and active `SafeImage` reference.
#[derive(Debug)]
pub struct FrameState {
  image: Option<Arc<SafeImage>>,
  render_id: u32,
  acknowledged_seq: u32,
  passes: PassMask,
  viewport_pose: ViewportPose,
  active_workers: Vec<ActiveWorkerEntry>,
  splits: Vec<OverlayRect>,
  completed: Vec<OverlayRect>,
}

impl Default for FrameState {
  fn default() -> Self {
    Self::new()
  }
}

impl FrameState {
  #[must_use]
  pub const fn new() -> Self {
    Self {
      image: None,
      render_id: 0,
      acknowledged_seq: 0,
      passes: PassMask::DEFAULT,
      viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 1.0, 0.0),
      active_workers: Vec::new(),
      splits: Vec::new(),
      completed: Vec::new(),
    }
  }

  #[must_use]
  pub const fn has_active_render(&self) -> bool {
    !self.active_workers.is_empty()
  }

  /// Resets `acknowledged_seq` to `0`, clears historical ephemeral overlay events, and marks any
  /// cached framebuffer dirty for a newly connected client session.
  pub fn begin_session(&mut self) {
    self.acknowledged_seq = 0;
    self.splits.clear();
    self.completed.clear();
    if let Some(image) = &self.image {
      image.mark_all_dirty();
    }
  }

  /// Advances `acknowledged_seq` without restarting the render when a command is a spatial or
  /// configuration no-op.
  pub const fn acknowledge_seq(&mut self, seq: u32) {
    self.acknowledged_seq = seq;
  }

  /// Drops `FrameState`'s `Arc<SafeImage>` clone before the coordinator inspects
  /// `Arc::strong_count` to decide whether the buffer can be reused in place without racing an
  /// active lock-free reader.
  pub(super) fn release_image(&mut self) {
    self.image = None;
  }

  pub(super) fn start_render<I>(
    &mut self,
    start: RenderStart,
    workers: I,
    initial_splits: Vec<OverlayRect>,
  ) where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.image = Some(start.image);
    self.render_id = self.render_id.wrapping_add(1);
    self.acknowledged_seq = start.acknowledged_seq;
    self.passes = start.passes;
    self.viewport_pose = start.viewport_pose;
    self.refresh_workers(workers);
    assert!(!self.active_workers.is_empty(), "render must start with at least one active task");
    self.splits = initial_splits;
    self.completed.clear();
  }

  pub(super) fn record_split<I>(
    &mut self,
    workers: I,
    split_pair: Option<[OverlayRect; 2]>,
    cropped: [Option<OverlayRect>; 4],
  ) where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.refresh_workers(workers);
    if let Some(pair) = split_pair {
      self.splits.extend(pair);
    }
    self.completed.extend(cropped.into_iter().flatten());
  }

  pub(super) fn complete_task<I>(&mut self, workers: I, completed: OverlayRect)
  where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.refresh_workers(workers);
    self.completed.push(completed);
  }

  pub(super) fn refresh_workers<I>(&mut self, workers: I)
  where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.active_workers.clear();
    self.active_workers.extend(workers);
  }

  pub(super) fn abort_render(&mut self) {
    self.image = None;
    self.active_workers.clear();
    self.splits.clear();
    self.completed.clear();
  }
}

/// Validates that `first` and `second` share an exact vertical or horizontal split seam and returns
/// their union rectangle.
pub(super) const fn union_adjacent_rects(first: Rect<u32>, second: Rect<u32>) -> Rect<u32> {
  let first_end = Point::new(first.origin.x + first.size.width, first.origin.y + first.size.height);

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

  Rect::new(
    first.origin,
    Size::new(
      (second.origin.x + second.size.width) - first.origin.x,
      (second.origin.y + second.size.height) - first.origin.y,
    ),
  )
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
  assert_send_sync::<ActiveWorker>();
  assert_send_sync::<OverlayRect>();
  assert_send_sync::<FrameUpdate>();
  assert_send_sync::<FrameCursor>();
  assert_send_sync::<FrameWatermark>();
  assert_send_sync::<FrameState>();
};

#[cfg(test)]
#[path = "frame_test.rs"]
mod tests;
