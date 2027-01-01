use std::sync::Arc;

use fractal_core::{CartesianSpace, Rect, SafeImage, Size};

use self::scheduler::{StageDispatch, WorkerScheduler};
use super::config::RenderConfig;
use super::frame::{FrameState, OverlayRect, RenderStart};
use super::pass::PassMask;
use super::task::{RenderResult, SplitWork};
use super::valid_rects::{
  NextStage,
  ValidRects,
  cropped_regions,
  decompose_exposed_regions,
  exact_integer_pan,
};
use super::viewport::ViewportState;

mod command;
mod scheduler;

pub use self::command::{BeginCommand, PendingBatch, RenderCommand, WorkerAssignment};

/// Runtime-agnostic command coalescing, lossless integer-pan `ValidRects` tracker, and staged
/// render orchestrator delegating worker slots and work stealing to `WorkerScheduler`.
#[derive(Debug)]
pub struct RenderCoordinator {
  config: RenderConfig,
  active_stage: PassMask,
  valid_rects: ValidRects,
  valid_rects_baseline: ValidRects,
  viewport: Option<ViewportState>,
  surface_epoch: u32,
  pan_x: i32,
  pan_y: i32,
  has_valid_render: bool,
  scheduler: WorkerScheduler,
}

impl RenderCoordinator {
  #[must_use]
  pub fn new(config: RenderConfig) -> Self {
    let max_threads = usize::try_from(config.max_threads().get()).expect("u32 fits in usize");
    let active_stage = config.passes.first_stage();
    Self {
      config,
      active_stage,
      valid_rects: ValidRects::empty(),
      valid_rects_baseline: ValidRects::empty(),
      viewport: None,
      surface_epoch: 0,
      pan_x: 0,
      pan_y: 0,
      has_valid_render: false,
      scheduler: WorkerScheduler::new(max_threads),
    }
  }

  pub fn begin_command(&mut self, seq: u32, command: RenderCommand) -> BeginCommand {
    if let RenderCommand::SetSize { size } = command {
      if self.has_valid_render
        && self.viewport.as_ref().and_then(ViewportState::allocated_image_size) == Some(size)
      {
        return BeginCommand::AcknowledgeNoOp { seq };
      }
      self.cancel_active_workers();
      return BeginCommand::Drain { batch: PendingBatch::from_size(seq, size) };
    }

    let exact_pan = match &command {
      RenderCommand::TransformView { transform } => exact_integer_pan(*transform),
      RenderCommand::SetView { .. }
      | RenderCommand::ResetView
      | RenderCommand::SetConfig { .. } => None,
      RenderCommand::SetSize { .. } => unreachable!("SetSize handled above"),
    };
    let changed = self.apply_non_size_command(command);
    if !changed && (self.has_valid_render || self.viewport.is_none()) {
      return BeginCommand::AcknowledgeNoOp { seq };
    }
    self.cancel_active_workers();
    let pan_shift = if changed { exact_pan } else { None };
    BeginCommand::Drain { batch: PendingBatch::render(seq, pan_shift) }
  }

  pub fn begin_pause(&mut self) -> Option<PendingBatch> {
    if self.is_all_workers_available() {
      return None;
    }
    self.cancel_active_workers();
    Some(PendingBatch::paused())
  }

  pub fn cancel_active_workers(&self) {
    self.scheduler.cancel_active_workers();
  }

  pub fn reclaim_worker(&mut self, worker_id: usize) {
    self.scheduler.reclaim_worker(worker_id);
  }

  pub fn apply_queued_command(
    &mut self,
    batch: &mut PendingBatch,
    seq: u32,
    command: RenderCommand,
  ) {
    batch.acknowledged_seq = Some(seq);
    match command {
      RenderCommand::SetSize { size } => {
        batch.pending_space_size = Some(size);
        batch.pan_shift = None;
        batch.should_render = true;
      }
      RenderCommand::SetConfig { config } => {
        self.apply_non_size_command(RenderCommand::SetConfig { config });
        batch.pan_shift = None;
        batch.should_render = true;
      }
      RenderCommand::TransformView { transform } => {
        if let Some(size) = batch.pending_space_size.take() {
          self.sync_viewport_space_size(size);
          batch.pan_shift = None;
        }
        let exact_pan = exact_integer_pan(transform);
        let changed = self.apply_non_size_command(RenderCommand::TransformView { transform });
        if changed {
          batch.pan_shift = match (batch.pan_shift, exact_pan) {
            (Some((total_x, total_y)), Some((dx, dy))) => {
              total_x.checked_add(dx).zip(total_y.checked_add(dy))
            }
            _ => None,
          };
        }
        batch.should_render = true;
      }
      RenderCommand::SetView { view } => {
        if let Some(size) = batch.pending_space_size.take() {
          self.sync_viewport_space_size(size);
        }
        self.apply_non_size_command(RenderCommand::SetView { view });
        batch.pan_shift = None;
        batch.should_render = true;
      }
      RenderCommand::ResetView => {
        if let Some(size) = batch.pending_space_size.take() {
          self.sync_viewport_space_size(size);
        }
        self.apply_non_size_command(RenderCommand::ResetView);
        batch.pan_shift = None;
        batch.should_render = true;
      }
    }
  }

  #[must_use]
  #[expect(
    clippy::needless_pass_by_value,
    reason = "consumes PendingBatch so each batch finishes at most once"
  )]
  pub fn finish_batch(
    &mut self,
    batch: PendingBatch,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    assert!(
      self.is_all_workers_available(),
      "all cancelled workers must be reclaimed before finishing batch"
    );

    if let Some(size) = self.viewport.as_ref().and_then(ViewportState::allocated_image_size) {
      self.valid_rects.restore_to_published(
        &self.valid_rects_baseline,
        frame_state.published_completed_passes(),
        size,
      );
    } else {
      self.valid_rects.clear();
    }
    self.scheduler.clear_pending_regions();

    if let Some(size) = batch.pending_space_size {
      self.sync_viewport_space_size(size);
    }

    if !batch.should_render {
      self.has_valid_render = false;
      self.valid_rects.clear();
      self.valid_rects_baseline.clear();
      frame_state.abort_render();
      return Vec::new();
    }
    if self.viewport.is_none() {
      return Vec::new();
    }
    let acknowledged_seq = batch.acknowledged_seq.expect("render batch carries command sequence");
    self.start_render(acknowledged_seq, batch.pan_shift, frame_state)
  }

  #[must_use]
  pub fn complete_worker(
    &mut self,
    worker_id: usize,
    result: RenderResult,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    match result {
      RenderResult::Split { split } => self.complete_split(worker_id, *split, frame_state),
      RenderResult::Complete => self.complete_finished_worker(worker_id, frame_state),
      RenderResult::Yield { work } => {
        let dispatch = stage_dispatch(&self.config, self.active_stage, self.viewport.as_ref());
        let assignment = self.scheduler.resume_yield(worker_id, *work, dispatch);
        frame_state.refresh_workers(
          self.scheduler.active_worker_entries(),
          self.scheduler.pending_regions(),
        );
        vec![assignment]
      }
      RenderResult::Cancelled => {
        unreachable!("cancelled worker results must be reclaimed during drain")
      }
    }
  }

  #[must_use]
  pub const fn is_all_workers_available(&self) -> bool {
    self.scheduler.is_all_workers_available()
  }

  fn complete_split(
    &mut self,
    worker_id: usize,
    split: SplitWork,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    let dispatch = stage_dispatch(&self.config, self.active_stage, self.viewport.as_ref());
    let outcome = self.scheduler.apply_split(worker_id, split, dispatch);
    let worker_id_u32 = u32::try_from(worker_id).expect("worker_id fits in u32");
    let cropped = if self.is_final_stage() {
      let last_pass =
        u32::try_from(self.config.passes.last_pass()).expect("pass index fits in u32");
      cropped_regions(outcome.previous_bounds, outcome.remaining_bounds)
        .map(|rect| rect.map(|bounds| OverlayRect::new(worker_id_u32, last_pass, bounds)))
    } else {
      [None; 4]
    };
    frame_state.record_split(
      self.scheduler.active_worker_entries(),
      self.scheduler.pending_regions(),
      outcome.split_pair,
      cropped,
    );
    outcome.assignments
  }

  fn complete_finished_worker(
    &mut self,
    worker_id: usize,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    let completed_bounds = self.scheduler.take_completed_bounds(worker_id);
    let image = self
      .viewport
      .as_ref()
      .expect("completed worker requires initialized viewport")
      .current_image();
    let dispatch = stage_dispatch(&self.config, self.active_stage, self.viewport.as_ref());
    if let Some(assignment) = self.scheduler.assign_next_pending(&image, dispatch) {
      let completed_overlay = self.final_stage_overlay(worker_id, completed_bounds);
      frame_state.refresh_after_completion(
        self.scheduler.active_worker_entries(),
        self.scheduler.pending_regions(),
        &self.valid_rects,
        completed_overlay,
      );
      return vec![assignment];
    }

    if self.is_all_workers_available() {
      let viewport_size = image.size();
      self.valid_rects.record_stage_completed(self.active_stage, viewport_size);
      if let Some(next_stage) = self.valid_rects.next_stage(self.config.passes, viewport_size) {
        return self.launch_next_stage(next_stage, frame_state);
      }
      let completed_overlay = self.final_stage_overlay(worker_id, completed_bounds);
      frame_state.refresh_after_completion(
        self.scheduler.active_worker_entries(),
        self.scheduler.pending_regions(),
        &self.valid_rects,
        completed_overlay,
      );
      return Vec::new();
    }

    self.scheduler.schedule_splits(self.active_stage, self.config.thread_count().get());
    let completed_overlay = self.final_stage_overlay(worker_id, completed_bounds);
    frame_state.refresh_after_completion(
      self.scheduler.active_worker_entries(),
      self.scheduler.pending_regions(),
      &self.valid_rects,
      completed_overlay,
    );
    Vec::new()
  }

  fn final_stage_overlay(&self, worker_id: usize, bounds: Rect<u32>) -> Option<OverlayRect> {
    self.is_final_stage().then(|| {
      let worker_id_u32 = u32::try_from(worker_id).expect("worker_id fits in u32");
      let last_pass =
        u32::try_from(self.config.passes.last_pass()).expect("pass index fits in u32");
      OverlayRect::new(worker_id_u32, last_pass, bounds)
    })
  }

  fn sync_viewport_space_size(&mut self, size: Size<u32>) {
    if let Some(viewport) = &mut self.viewport {
      viewport.set_space_size(size);
    } else {
      self.viewport = Some(ViewportState::new_space_only(size, self.config.fractal.default_view()));
    }
  }

  fn apply_non_size_command(&mut self, command: RenderCommand) -> bool {
    match command {
      RenderCommand::SetSize { .. } => {
        unreachable!("SetSize is handled in begin_command and apply_queued_command")
      }
      RenderCommand::TransformView { transform } => {
        self.update_viewport_space(|space| space.transform_view(transform))
      }
      RenderCommand::SetView { view } => self.update_viewport_space(|space| space.set_view(view)),
      RenderCommand::ResetView => {
        let view = self.config.fractal.default_view();
        self.update_viewport_space(|space| space.set_view(view))
      }
      RenderCommand::SetConfig { config } => {
        assert_eq!(
          config.max_threads(),
          self.config.max_threads(),
          "max_threads is fixed for coordinator lifetime"
        );
        if self.config == config {
          return false;
        }
        self.config = config;
        true
      }
    }
  }

  fn update_viewport_space(&mut self, mutate: impl FnOnce(&mut CartesianSpace)) -> bool {
    self.viewport.as_mut().is_some_and(|viewport| viewport.update_space(mutate))
  }

  fn start_render(
    &mut self,
    acknowledged_seq: u32,
    pan_shift: Option<(i32, i32)>,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    if let Some((dx, dy)) = pan_shift
      && let Some(assignments) = self.try_start_pan_render(acknowledged_seq, dx, dy, frame_state)
    {
      return assignments;
    }

    frame_state.release_image();
    self.valid_rects.clear();
    self.surface_epoch = next_surface_epoch(self.surface_epoch);
    self.pan_x = 0;
    self.pan_y = 0;

    let stage = self.config.passes.first_stage();
    let viewport = self.viewport.as_mut().expect("render requires initialized viewport");
    let image = viewport.acquire_writable_image(!stage.includes_full_tile_coarse());
    self.launch_initial_stage(
      image,
      NextStage { stage, valid_rect: None },
      acknowledged_seq,
      frame_state,
    )
  }

  fn try_start_pan_render(
    &mut self,
    acknowledged_seq: u32,
    dx: i32,
    dy: i32,
    frame_state: &mut FrameState,
  ) -> Option<Vec<WorkerAssignment>> {
    if !self.has_valid_render || frame_state.needs_full_sync() {
      return None;
    }
    let size = self.viewport.as_ref()?.allocated_image_size()?;

    if dx == 0 && dy == 0 {
      let Some(next_stage) = self.valid_rects.next_stage(self.config.passes, size) else {
        frame_state.acknowledge_seq(acknowledged_seq);
        return Some(Vec::new());
      };
      let image = self.viewport.as_ref()?.current_image();
      return Some(self.launch_initial_stage(image, next_stage, acknowledged_seq, frame_state));
    }

    let next_pan_x = self.pan_x.checked_add(dx)?;
    let next_pan_y = self.pan_y.checked_add(dy)?;

    let mut shifted_rects = self.valid_rects;
    let valid_bounds = shifted_rects.shift(dx, dy, size)?;
    let next_stage = shifted_rects.next_stage(self.config.passes, size)?;

    frame_state.release_image();
    let image = self.viewport.as_mut()?.acquire_shifted_image(dx, dy, valid_bounds)?;
    self.valid_rects = shifted_rects;
    self.pan_x = next_pan_x;
    self.pan_y = next_pan_y;
    Some(self.launch_initial_stage(image, next_stage, acknowledged_seq, frame_state))
  }

  fn launch_initial_stage(
    &mut self,
    image: Arc<SafeImage>,
    next_stage: NextStage,
    acknowledged_seq: u32,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    self.valid_rects_baseline = self.valid_rects;
    let pose =
      stage_dispatch(&self.config, next_stage.stage, self.viewport.as_ref()).cartesian_space.pose();
    let assignments = self.dispatch_stage(&image, next_stage);
    let initial_pass =
      u32::try_from(next_stage.stage.first_pass()).expect("pass index fits in u32");
    let initial_splits = if assignments.len() > 1 {
      assignments
        .iter()
        .map(|assignment| {
          let worker_id = u32::try_from(assignment.worker_id).expect("worker_id fits in u32");
          OverlayRect::new(worker_id, initial_pass, assignment.task.work.image().bounds())
        })
        .collect()
    } else {
      Vec::new()
    };

    self.has_valid_render = true;
    frame_state.start_render(
      RenderStart {
        image,
        acknowledged_seq,
        passes: self.config.passes,
        stage_passes: next_stage.stage,
        valid_rects: self.valid_rects,
        viewport_pose: pose,
        surface_epoch: self.surface_epoch,
        pan_x: self.pan_x,
        pan_y: self.pan_y,
      },
      self.scheduler.active_worker_entries(),
      self.scheduler.pending_regions(),
      initial_splits,
    );
    assignments
  }

  fn launch_next_stage(
    &mut self,
    next_stage: NextStage,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    debug_assert!(
      self.is_all_workers_available(),
      "all workers must finish current stage before launching next stage"
    );
    let image =
      self.viewport.as_ref().expect("next stage requires initialized viewport").current_image();
    let assignments = self.dispatch_stage(&image, next_stage);
    frame_state.advance_stage(
      next_stage.stage,
      &self.valid_rects,
      self.scheduler.active_worker_entries(),
      self.scheduler.pending_regions(),
    );
    assignments
  }

  fn dispatch_stage(
    &mut self,
    image: &Arc<SafeImage>,
    next_stage: NextStage,
  ) -> Vec<WorkerAssignment> {
    let NextStage { stage, valid_rect } = next_stage;
    self.active_stage = stage;
    let regions = decompose_exposed_regions(image.size(), valid_rect);
    let dispatch = stage_dispatch(&self.config, stage, self.viewport.as_ref());
    self.scheduler.dispatch_stage(image, &regions, dispatch)
  }

  const fn is_final_stage(&self) -> bool {
    self.active_stage.last_pass() == self.config.passes.last_pass()
  }
}

const fn stage_dispatch<'a>(
  config: &'a RenderConfig,
  active_stage: PassMask,
  viewport: Option<&ViewportState>,
) -> StageDispatch<'a> {
  let cartesian_space =
    viewport.expect("worker task requires initialized viewport").cartesian_space();
  StageDispatch { config, active_stage, cartesian_space }
}

const fn next_surface_epoch(previous: u32) -> u32 {
  let next = previous.wrapping_add(1);
  if next == 0 { 1 } else { next }
}

#[cfg(test)]
#[path = "coordinator_test/lifecycle_test.rs"]
mod lifecycle_test;
#[cfg(test)]
#[path = "coordinator_test/pan_shift_test.rs"]
mod pan_shift_test;
#[cfg(test)]
#[path = "coordinator_test/trace_test.rs"]
mod trace_test;
