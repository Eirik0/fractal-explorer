use std::sync::Arc;

use fractal_core::{DirtyTile, Point, Rect, SafeImage, Size, TaskControl, ViewportPose};

use super::pass::{PASS_COUNT, PASSES, PassMask};
use super::valid_rects::ValidRects;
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
  pub surface_epoch: u32,
  pub pan_x: i32,
  pub pan_y: i32,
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
    let PollSnapshot { pass_index, completed_passes, pass_progress, workers, active_watermark } =
      self.snapshot_poll_state(state, expected_size)?;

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
    state.record_published_passes(completed_passes);

    Some(FrameUpdate {
      render_id: state.render_id,
      acknowledged_seq: state.acknowledged_seq,
      pass_index,
      completed_passes,
      enabled_passes,
      pass_progress,
      viewport_pose: state.viewport_pose,
      surface_epoch: state.surface_epoch,
      pan_x: state.pan_x,
      pan_y: state.pan_y,
      image,
      workers,
      splits: std::mem::take(&mut state.splits),
      completed: std::mem::take(&mut state.completed),
      tiles,
    })
  }

  fn snapshot_poll_state(
    &self,
    state: &FrameState,
    expected_size: Size<u32>,
  ) -> Option<PollSnapshot> {
    if state.active_workers.is_empty() {
      if self.watermark.matches_idle(state.render_id, state.acknowledged_seq) {
        return None;
      }
      let final_pass = u32::try_from(state.passes.last_pass()).expect("pass index fits in u32");
      return Some(PollSnapshot {
        pass_index: final_pass,
        completed_passes: u32::from(state.passes.bits()),
        pass_progress: compute_idle_pass_progress(state.passes),
        workers: Vec::new(),
        active_watermark: None,
      });
    }

    if state.is_in_coarse_first_pass() {
      return None;
    }

    let (pass_index, completed_passes, pass_progress, workers) =
      snapshot_active_state(state, expected_size);
    let watermark = ActiveWatermark {
      render_id: state.render_id,
      acknowledged_seq: state.acknowledged_seq,
      pass_progress,
    };
    Some(PollSnapshot {
      pass_index,
      completed_passes,
      pass_progress,
      workers,
      active_watermark: Some(watermark),
    })
  }
}

struct PollSnapshot {
  pass_index: u32,
  completed_passes: u32,
  pass_progress: [u8; PASS_COUNT],
  workers: Vec<ActiveWorker>,
  active_watermark: Option<ActiveWatermark>,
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
  pub(super) valid_rects: ValidRects,
  pub(super) viewport_pose: ViewportPose,
  pub(super) surface_epoch: u32,
  pub(super) pan_x: i32,
  pub(super) pan_y: i32,
}

/// Producer-owned render telemetry and active `SafeImage` reference.
#[derive(Debug)]
pub struct FrameState {
  image: Option<Arc<SafeImage>>,
  render_id: u32,
  acknowledged_seq: u32,
  passes: PassMask,
  stage_passes: PassMask,
  valid_rects: ValidRects,
  published_completed_passes: u16,
  previous_published_completed_passes: u16,
  needs_full_sync: bool,
  viewport_pose: ViewportPose,
  surface_epoch: u32,
  pan_x: i32,
  pan_y: i32,
  active_workers: Vec<ActiveWorkerEntry>,
  pending_regions: Vec<Rect<u32>>,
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
      valid_rects: ValidRects::empty(),
      published_completed_passes: 0,
      previous_published_completed_passes: 0,
      needs_full_sync: false,
      viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 1.0, 0.0),
      surface_epoch: 0,
      pan_x: 0,
      pan_y: 0,
      active_workers: Vec::new(),
      pending_regions: Vec::new(),
      splits: Vec::new(),
      completed: Vec::new(),
    }
  }

  /// Returns the current monotonic `render_id` (`0` before the first render starts).
  #[must_use]
  pub const fn render_id(&self) -> u32 {
    self.render_id
  }

  /// Resets `acknowledged_seq` to `0`, clears historical ephemeral overlay events, and marks any
  /// cached framebuffer dirty for a newly connected client session.
  pub fn begin_session(&mut self) {
    self.acknowledged_seq = 0;
    self.published_completed_passes = 0;
    self.previous_published_completed_passes = 0;
    self.needs_full_sync = self.image.is_some();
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

  /// Rolls back the most recent `FrameCursor::poll` pass-publication record when a shared-memory
  /// host cancels an unconsumed `READY` frame slot before the presenter reads it.
  pub const fn rollback_last_publish(&mut self) {
    self.published_completed_passes = self.previous_published_completed_passes;
  }

  pub(super) const fn published_completed_passes(&self) -> u16 {
    self.published_completed_passes
  }

  pub(super) const fn needs_full_sync(&self) -> bool {
    self.needs_full_sync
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
    pending_regions: &[Rect<u32>],
    initial_splits: Vec<OverlayRect>,
  ) where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    let same_epoch = self.surface_epoch == start.surface_epoch;
    assert!(
      !same_epoch || !self.needs_full_sync,
      "same-epoch pan render cannot start before full session sync"
    );
    self.image = Some(start.image);
    self.render_id = self.render_id.wrapping_add(1);
    self.acknowledged_seq = start.acknowledged_seq;
    self.passes = start.passes;
    self.stage_passes = start.stage_passes;
    self.valid_rects = start.valid_rects;
    self.published_completed_passes = 0;
    self.previous_published_completed_passes = 0;
    self.needs_full_sync = false;
    self.viewport_pose = start.viewport_pose;
    self.surface_epoch = start.surface_epoch;
    self.pan_x = start.pan_x;
    self.pan_y = start.pan_y;
    self.refresh_workers(workers, pending_regions);
    assert!(!self.active_workers.is_empty(), "render must start with at least one active task");
    self.splits = initial_splits;
    self.completed.clear();
  }

  pub(super) fn advance_stage<I>(
    &mut self,
    next_stage: PassMask,
    valid_rects: &ValidRects,
    workers: I,
    pending_regions: &[Rect<u32>],
  ) where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.stage_passes = next_stage;
    self.valid_rects = *valid_rects;
    self.refresh_workers(workers, pending_regions);
    assert!(!self.active_workers.is_empty(), "next render stage must start with active tasks");
  }

  pub(super) fn record_split<I>(
    &mut self,
    workers: I,
    pending_regions: &[Rect<u32>],
    split_pair: Option<[OverlayRect; 2]>,
    cropped: [Option<OverlayRect>; 4],
  ) where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.refresh_workers(workers, pending_regions);
    if let Some(pair) = split_pair {
      self.splits.extend(pair);
    }
    self.completed.extend(cropped.into_iter().flatten());
  }

  pub(super) fn refresh_after_completion<I>(
    &mut self,
    workers: I,
    pending_regions: &[Rect<u32>],
    valid_rects: &ValidRects,
    completed: Option<OverlayRect>,
  ) where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.valid_rects = *valid_rects;
    self.refresh_workers(workers, pending_regions);
    if let Some(rect) = completed {
      self.completed.push(rect);
    }
  }

  pub(super) fn refresh_workers<I>(&mut self, workers: I, pending_regions: &[Rect<u32>])
  where
    I: IntoIterator<Item = ActiveWorkerEntry>,
  {
    self.active_workers.clear();
    self.active_workers.extend(workers);
    self.pending_regions.clear();
    self.pending_regions.extend_from_slice(pending_regions);
  }

  pub(super) fn abort_render(&mut self) {
    self.image = None;
    self.valid_rects.clear();
    self.published_completed_passes = 0;
    self.previous_published_completed_passes = 0;
    self.needs_full_sync = false;
    self.active_workers.clear();
    self.pending_regions.clear();
    self.splits.clear();
    self.completed.clear();
  }

  const fn record_published_passes(&mut self, completed_passes: u32) {
    self.previous_published_completed_passes = self.published_completed_passes;
    #[expect(
      clippy::cast_possible_truncation,
      reason = "completed_passes uses only PASS_COUNT <= 13 bits and fits in u16"
    )]
    {
      self.published_completed_passes |= completed_passes as u16;
    }
    self.needs_full_sync = false;
  }

  fn can_publish_live_updates(&self, expected_size: Size<u32>) -> bool {
    self.image.as_ref().is_some_and(|image| image.size() == expected_size)
      && !self.active_workers.is_empty()
  }

  fn is_in_coarse_first_pass(&self) -> bool {
    self.stage_passes.first_pass() == self.passes.first_pass()
      && self.stage_passes.starts_with_coarse_pass()
      && (!self.pending_regions.is_empty()
        || self
          .active_workers
          .iter()
          .any(|entry| usize::from(entry.control.current_pass()) == self.stage_passes.first_pass()))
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

fn compute_idle_pass_progress(passes: PassMask) -> [u8; PASS_COUNT] {
  let mut progress = [0_u8; PASS_COUNT];
  for (pass_index, _) in passes.iter_from(0) {
    progress[pass_index] = u8::MAX;
  }
  progress
}

fn snapshot_active_state(
  state: &FrameState,
  image_size: Size<u32>,
) -> (u32, u32, [u8; PASS_COUNT], Vec<ActiveWorker>) {
  let passes = state.passes;
  let stage_passes = state.stage_passes;
  let valid_rects = &state.valid_rects;
  let active_workers = &state.active_workers;
  let pending_regions = &state.pending_regions;
  let stage_bits = stage_passes.bits();
  let mut min_pass = if pending_regions.is_empty() {
    u8::MAX
  } else {
    u8::try_from(stage_passes.first_pass()).expect("pass index fits in u8")
  };
  let mut remaining = [0_u64; PASS_COUNT];
  let mut workers = Vec::with_capacity(active_workers.len());
  for entry in active_workers {
    // Load `samples_remaining` (`Acquire`) before `current_pass` (`Acquire`), reversing the
    // worker's `set_current_pass(next, Release) -> set_samples_remaining(rem, Release)` order.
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
    let current_remaining = worker_remaining.saturating_sub(future_samples).clamp(1, current_total);
    remaining[current_pass] = remaining[current_pass].saturating_add(current_remaining);
  }

  for &queued in pending_regions {
    for (pass_index, pass) in stage_passes.iter_from(0) {
      remaining[pass_index] = remaining[pass_index].saturating_add(pass.total_samples(queued.size));
    }
  }

  let mut progress = [0_u8; PASS_COUNT];
  let mut completed_passes = 0_u32;
  let full_viewport = Rect::new(Point::new(0, 0), image_size);
  for (pass_index, pass) in passes.iter_from(0) {
    let total = pass.total_samples(image_size);
    let pass_bit = 1_u16 << pass_index;
    let pass_remaining = if (stage_bits & pass_bit) != 0 {
      remaining[pass_index]
    } else if valid_rects.rect_for(pass_index) == Some(full_viewport) {
      0
    } else {
      let preserved =
        valid_rects.rect_for(pass_index).map_or(0, |rect| pass.total_samples(rect.size));
      total.saturating_sub(preserved).max(1)
    };
    progress[pass_index] = encode_progress_byte(total, pass_remaining);
    if pass_remaining == 0 {
      completed_passes |= 1_u32 << pass_index;
    }
  }
  (u32::from(min_pass), completed_passes, progress, workers)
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
