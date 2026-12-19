use std::sync::Arc;

use fractal_core::{Point, Rect, SafeImage, Size, TaskControl, ViewportPose};

use super::pass::PassMask;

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
  pub cursors: Vec<Point<u32>>,
  pub splits: Vec<SplitLine>,
  pub completed: Vec<Rect<u32>>,
  pub tiles: Vec<Rect<u32>>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct FrameWatermark {
  idle_state: Option<(u32, u32)>,
  active_state: Option<(u32, u32, u32)>,
  active_cursors: Vec<Point<u32>>,
}

impl FrameWatermark {
  const fn new() -> Self {
    Self { idle_state: None, active_state: None, active_cursors: Vec::new() }
  }

  fn matches_idle(&self, render_id: u32, acknowledged_seq: u32) -> bool {
    self.idle_state == Some((render_id, acknowledged_seq))
  }

  fn record_idle(&mut self, render_id: u32, acknowledged_seq: u32) {
    self.idle_state = Some((render_id, acknowledged_seq));
    self.active_state = None;
    self.active_cursors.clear();
  }

  fn matches_active(
    &self,
    render_id: u32,
    acknowledged_seq: u32,
    pass_index: u32,
    cursors: &[Point<u32>],
  ) -> bool {
    self.active_state == Some((render_id, acknowledged_seq, pass_index))
      && self.active_cursors == cursors
  }

  fn record_active(
    &mut self,
    render_id: u32,
    acknowledged_seq: u32,
    pass_index: u32,
    cursors: &[Point<u32>],
  ) {
    self.idle_state = None;
    self.active_state = Some((render_id, acknowledged_seq, pass_index));
    self.active_cursors.clear();
    self.active_cursors.extend_from_slice(cursors);
  }
}

/// Consumer-owned stream cursor tracking unsent overlay offsets and duplicate-poll watermarks
/// without mutating producer [`FrameState`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FrameCursor {
  last_render_id: Option<u32>,
  sent_splits_len: usize,
  sent_completed_len: usize,
  watermark: FrameWatermark,
}

impl FrameCursor {
  #[must_use]
  pub const fn new() -> Self {
    Self {
      last_render_id: None,
      sent_splits_len: 0,
      sent_completed_len: 0,
      watermark: FrameWatermark::new(),
    }
  }

  /// Drains `SafeImage`'s compact dirty-tile bitmask (`<= 1 KiB`) and captures frame metadata +
  /// `Arc<SafeImage>` without reading pixel payloads, keeping multi-megabyte pixel copies lock-free
  /// outside the producer mutex.
  #[must_use]
  pub fn poll(&mut self, state: &FrameState, expected_size: Size<u32>) -> Option<FrameUpdate> {
    let image = state.image.as_ref()?;
    if image.size() != expected_size {
      return None;
    }

    let enabled_passes = u32::from(state.passes.bits());
    let (pass_index, completed_passes, cursors, render_active) = if state.active_controls.is_empty()
    {
      if self.watermark.matches_idle(state.render_id, state.acknowledged_seq) {
        return None;
      }
      let final_pass = u32::try_from(state.passes.last_pass()).expect("pass index fits in u32");
      (final_pass, enabled_passes, Vec::new(), false)
    } else {
      let min_pass = state
        .active_controls
        .iter()
        .map(|control| control.current_pass())
        .min()
        .expect("non-empty active_controls");
      let active_pass = u32::from(min_pass);
      let completed = enabled_passes & ((1_u32 << active_pass) - 1);
      let active_cursors =
        state.active_controls.iter().filter_map(|control| control.current_pixel()).collect();
      (active_pass, completed, active_cursors, true)
    };

    // Hold initial publication while any worker is still on a coarse first pass (`step > 1`) so
    // dirty tiles stay accumulated until 100% of the viewport reflects the new pose coherently.
    if render_active && completed_passes == 0 && state.passes.starts_with_coarse_pass() {
      return None;
    }

    let (splits_offset, completed_offset) = if self.last_render_id == Some(state.render_id) {
      (self.sent_splits_len, self.sent_completed_len)
    } else {
      (0, 0)
    };
    let has_unsent_overlays =
      splits_offset < state.splits.len() || completed_offset < state.completed.len();

    let mut tiles = Vec::new();
    image.drain_dirty_tiles(|rect| tiles.push(rect));

    if render_active
      && tiles.is_empty()
      && !has_unsent_overlays
      && self.watermark.matches_active(
        state.render_id,
        state.acknowledged_seq,
        pass_index,
        &cursors,
      )
    {
      return None;
    }

    self.last_render_id = Some(state.render_id);
    self.sent_splits_len = state.splits.len();
    self.sent_completed_len = state.completed.len();
    if render_active {
      self.watermark.record_active(state.render_id, state.acknowledged_seq, pass_index, &cursors);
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
      image: Arc::clone(image),
      cursors,
      splits: state.splits[splits_offset..].to_vec(),
      completed: state.completed[completed_offset..].to_vec(),
      tiles,
    })
  }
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
  active_controls: Vec<Arc<TaskControl>>,
  splits: Vec<SplitLine>,
  completed: Vec<Rect<u32>>,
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
      viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 1.0),
      active_controls: Vec::new(),
      splits: Vec::new(),
      completed: Vec::new(),
    }
  }

  #[must_use]
  pub const fn has_active_render(&self) -> bool {
    !self.active_controls.is_empty()
  }

  /// Resets `acknowledged_seq` to `0` and marks any cached framebuffer dirty for a newly connected
  /// client session.
  pub fn begin_session(&mut self) {
    self.acknowledged_seq = 0;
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
    controls: I,
    initial_splits: Vec<SplitLine>,
  ) where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.image = Some(start.image);
    self.render_id = self.render_id.wrapping_add(1);
    self.acknowledged_seq = start.acknowledged_seq;
    self.passes = start.passes;
    self.viewport_pose = start.viewport_pose;
    self.refresh_controls(controls);
    assert!(!self.active_controls.is_empty(), "render must start with at least one active task");
    self.splits = initial_splits;
    self.completed.clear();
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
    self.splits.extend(split);
    self.completed.extend(cropped.into_iter().flatten());
  }

  pub(super) fn complete_task<I>(&mut self, controls: I, completed: Rect<u32>)
  where
    I: IntoIterator<Item = Arc<TaskControl>>,
  {
    self.refresh_controls(controls);
    self.completed.push(completed);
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
    self.splits.clear();
    self.completed.clear();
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
  assert_send_sync::<FrameUpdate>();
  assert_send_sync::<FrameCursor>();
  assert_send_sync::<FrameWatermark>();
  assert_send_sync::<FrameState>();
};

#[cfg(test)]
#[path = "frame_test.rs"]
mod tests;
