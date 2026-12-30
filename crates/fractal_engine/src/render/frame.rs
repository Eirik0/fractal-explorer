use std::sync::Arc;

use fractal_core::{DirtyTile, Point, Rect, SafeImage, Size, TaskControl, ViewportPose};

use super::pass::{PASS_COUNT, PASSES, PassMask};
use super::wake::FrameWakeLatch;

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
  pub pass_progress: [u8; PASS_COUNT],
  pub viewport_pose: ViewportPose,
  pub image: Arc<SafeImage>,
  pub workers: Vec<ActiveWorker>,
  pub splits: Vec<OverlayRect>,
  pub completed: Vec<OverlayRect>,
  pub tiles: Vec<DirtyTile>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ActiveWatermark {
  render_id: u32,
  acknowledged_seq: u32,
  pass_progress: [u8; PASS_COUNT],
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum FrameWatermarkState {
  #[default]
  Empty,
  Idle {
    render_id: u32,
    acknowledged_seq: u32,
  },
  Active(ActiveWatermark),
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

  fn matches_active(&self, active: ActiveWatermark, workers: &[ActiveWorker]) -> bool {
    self.state == FrameWatermarkState::Active(active) && self.active_workers == workers
  }

  fn record_active(&mut self, active: ActiveWatermark, workers: &[ActiveWorker]) {
    self.state = FrameWatermarkState::Active(active);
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

  /// Arms `wake_latch` strictly before polling when `state` is actively streaming live updates for
  /// `expected_size`, and disarms `wake_latch` whenever a frame is returned or live updates cannot
  /// currently publish (idle or mismatched viewport size).
  ///
  /// Callers must register their host waiter (`Notify::notified().enable()` or futex sequence
  /// load) strictly before calling `poll_with_wake`.
  ///
  /// `proof-ref: concurrency_01#edge-triggered-frame-wake-latch-dekker-ordering`
  #[must_use]
  pub fn poll_with_wake(
    &mut self,
    state: &mut FrameState,
    expected_size: Size<u32>,
    wake_latch: &FrameWakeLatch,
  ) -> Option<FrameUpdate> {
    let can_publish_live = state.can_publish_live_updates(expected_size);
    if can_publish_live {
      wake_latch.arm();
    }
    let frame = self.poll(state, expected_size);
    if frame.is_some() || !can_publish_live {
      wake_latch.disarm();
    }
    frame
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
    let (pass_index, completed_passes, pass_progress, workers, active_watermark) =
      if state.active_workers.is_empty() {
        if self.watermark.matches_idle(state.render_id, state.acknowledged_seq) {
          return None;
        }
        let final_pass = u32::try_from(state.passes.last_pass()).expect("pass index fits in u32");
        (final_pass, enabled_passes, compute_idle_pass_progress(state.passes), Vec::new(), None)
      } else {
        // Hold initial publication while any worker is still on a coarse first pass (`step > 1`)
        // so dirty tiles and initial splits stay accumulated and we skip lock-held worker/progress
        // work until 100% of the viewport reflects the new pose coherently.
        if state.stage_passes.starts_with_coarse_pass()
          && state.active_workers.iter().any(|entry| {
            usize::from(entry.control.current_pass()) == state.stage_passes.first_pass()
          })
        {
          return None;
        }
        let (active_pass, progress, workers) = snapshot_active_state(
          state.passes,
          state.stage_passes,
          expected_size,
          &state.active_workers,
        );
        let completed = enabled_passes & ((1_u32 << active_pass) - 1);
        let watermark = ActiveWatermark {
          render_id: state.render_id,
          acknowledged_seq: state.acknowledged_seq,
          pass_progress: progress,
        };
        (active_pass, completed, progress, workers, Some(watermark))
      };

    let mut tiles = Vec::new();
    image.drain_dirty_tiles(|tile| tiles.push(tile));

    if active_watermark.is_some()
      && tiles.is_empty()
      && state.completed.is_empty()
      && completed_passes == 0
      && pass_progress.iter().all(|&byte| byte == 0)
    {
      return None;
    }

    if let Some(active) = active_watermark
      && tiles.is_empty()
      && self.watermark.matches_active(active, &workers)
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
    if let Some(active) = active_watermark {
      self.watermark.record_active(active, &workers);
    } else {
      self.watermark.record_idle(state.render_id, state.acknowledged_seq);
    }

    Some(FrameUpdate {
      render_id: state.render_id,
      acknowledged_seq: state.acknowledged_seq,
      pass_index,
      completed_passes,
      enabled_passes,
      pass_progress,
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
  pub(super) stage_passes: PassMask,
  pub(super) viewport_pose: ViewportPose,
}

/// Producer-owned render telemetry and active `SafeImage` reference.
#[derive(Debug)]
pub struct FrameState {
  image: Option<Arc<SafeImage>>,
  render_id: u32,
  acknowledged_seq: u32,
  passes: PassMask,
  stage_passes: PassMask,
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
      stage_passes: PassMask::DEFAULT.first_stage(),
      viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 1.0, 0.0),
      active_workers: Vec::new(),
      splits: Vec::new(),
      completed: Vec::new(),
    }
  }

  /// Resets `acknowledged_seq` to `0`, clears historical ephemeral overlay events, and marks any
  /// cached framebuffer dirty for a newly connected client session.
  pub fn begin_session(&mut self) {
    self.acknowledged_seq = 0;
    self.splits.clear();
    self.completed.clear();
    if let Some(image) = &self.image {
      image.mark_written_dirty();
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
    self.stage_passes = start.stage_passes;
    self.viewport_pose = start.viewport_pose;
    self.refresh_workers(workers);
    assert!(!self.active_workers.is_empty(), "render must start with at least one active task");
    self.splits = initial_splits;
    self.completed.clear();
  }

  pub(super) fn advance_stage<I>(&mut self, next_stage: PassMask, workers: I)
  where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.stage_passes = next_stage;
    self.refresh_workers(workers);
    assert!(!self.active_workers.is_empty(), "next render stage must start with active tasks");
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

  fn can_publish_live_updates(&self, expected_size: Size<u32>) -> bool {
    self.image.as_ref().is_some_and(|image| image.size() == expected_size)
      && !self.active_workers.is_empty()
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

fn compute_idle_pass_progress(passes: PassMask) -> [u8; PASS_COUNT] {
  let mut progress = [0_u8; PASS_COUNT];
  for (pass_index, _) in passes.iter_from(0) {
    progress[pass_index] = u8::MAX;
  }
  progress
}

fn snapshot_active_state(
  passes: PassMask,
  stage_passes: PassMask,
  image_size: Size<u32>,
  active_workers: &[ActiveWorkerEntry],
) -> (u32, [u8; PASS_COUNT], Vec<ActiveWorker>) {
  let mut min_pass = u8::MAX;
  let mut remaining = [0_u64; PASS_COUNT];
  let mut workers = Vec::with_capacity(active_workers.len());
  for entry in active_workers {
    // Load `samples_remaining` (`Acquire`) before `current_pass` (`Acquire`), reversing the
    // worker's `set_current_pass(next, Release) -> set_samples_remaining(rem, Release)` order.
    // Observing pass `k + 1`'s remaining samples synchronizes-with its `Release` store so
    // `current_pass` is guaranteed `>= k + 1` on weakly ordered targets (ARM64), and deriving
    // `min_pass`, `ActiveWorker.pass_index`, and `pass_progress` from that single read prevents
    // tearing across pass transitions (`pass_progress[k] == 255` right before `current_pass`
    // advances to `k + 1` remains valid).
    let worker_remaining = entry.control.samples_remaining();
    let current_pass_u8 = entry.control.current_pass();
    let current_pass = usize::from(current_pass_u8);
    min_pass = min_pass.min(current_pass_u8);
    workers.push(ActiveWorker {
      worker_id: entry.worker_id,
      pass_index: u32::from(current_pass_u8),
      task_id: entry.task_id,
      bounds: entry.bounds,
      cursor: entry.control.current_pixel(),
    });

    let mut future_samples = 0_u64;
    for (future_pass, pass) in stage_passes.iter_after(current_pass) {
      let pass_samples = pass.total_samples(entry.bounds.size);
      remaining[future_pass] = remaining[future_pass].saturating_add(pass_samples);
      future_samples = future_samples.saturating_add(pass_samples);
    }
    let current_total = PASSES[current_pass].total_samples(entry.bounds.size);
    let current_remaining = worker_remaining.saturating_sub(future_samples).min(current_total);
    remaining[current_pass] = remaining[current_pass].saturating_add(current_remaining);
  }

  let stage_first = stage_passes.first_pass();
  let stage_last = stage_passes.last_pass();
  let mut progress = [0_u8; PASS_COUNT];
  for (pass_index, pass) in passes.iter_from(0) {
    progress[pass_index] = if pass_index < stage_first {
      u8::MAX
    } else if pass_index > stage_last {
      0
    } else {
      let total = pass.total_samples(image_size);
      encode_progress_byte(total, remaining[pass_index])
    };
  }
  (u32::from(min_pass), progress, workers)
}

const fn encode_progress_byte(total: u64, remaining: u64) -> u8 {
  if remaining == 0 {
    return u8::MAX;
  }
  if remaining >= total {
    return 0;
  }
  let completed = total - remaining;
  #[expect(
    clippy::cast_possible_truncation,
    reason = "completed < total guarantees (completed * 255) / total <= 254 fits in u8"
  )]
  {
    ((completed as u128 * u8::MAX as u128) / total as u128) as u8
  }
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
