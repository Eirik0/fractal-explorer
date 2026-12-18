use std::sync::Arc;

use fractal_core::{CartesianSpace, Point, Rect, Size, TaskControl};

use super::config::RenderConfig;
use super::frame::{FrameState, RenderStart, SplitLine, cropped_regions};
use super::pass::PASSES;
use super::task::{RenderResult, RenderTask, RenderWork};
use super::viewport::{INITIAL_BOUNDS, ViewportState, ZOOM_SENSITIVITY, partition_viewport};

#[derive(Clone, Debug)]
pub enum RenderCommand {
  SetSize { size: Size<u32> },
  Pan { offset: Point<f64> },
  Zoom { center: Point<f64>, delta: f64 },
  ResetView,
  SetConfig { config: RenderConfig },
}

#[derive(Debug)]
pub struct WorkerAssignment {
  pub worker_id: usize,
  pub task: RenderTask,
}

/// Result of [`RenderCoordinator::begin_command`], enforcing explicit `acknowledged_seq`
/// propagation on spatial/config no-ops across all runtime hosts.
#[derive(Debug)]
#[must_use]
pub enum BeginCommand {
  Drain { batch: PendingBatch },
  AcknowledgeNoOp { seq: u32 },
}

/// Coalesces resize, camera, config, and pause bursts while in-flight workers drain after
/// cancellation.
#[derive(Debug)]
#[must_use]
pub struct PendingBatch {
  pending_space_size: Option<Size<u32>>,
  acknowledged_seq: Option<u32>,
  should_render: bool,
}

impl PendingBatch {
  pub const fn pause(&mut self) {
    self.should_render = false;
  }

  pub const fn reset_acknowledged_seq(&mut self) {
    if self.acknowledged_seq.is_some() {
      self.acknowledged_seq = Some(0);
    }
  }

  const fn from_size(seq: u32, size: Size<u32>) -> Self {
    Self { pending_space_size: Some(size), acknowledged_seq: Some(seq), should_render: true }
  }

  const fn render(seq: u32) -> Self {
    Self { pending_space_size: None, acknowledged_seq: Some(seq), should_render: true }
  }

  const fn paused() -> Self {
    Self { pending_space_size: None, acknowledged_seq: None, should_render: false }
  }
}

#[derive(Debug)]
struct ActiveTask {
  control: Arc<TaskControl>,
  bounds: Rect<u32>,
}

/// Runtime-agnostic work-stealing scheduler and viewport/command coalescing state machine.
#[derive(Debug)]
pub struct RenderCoordinator {
  config: RenderConfig,
  viewport: Option<ViewportState>,
  has_valid_render: bool,
  available_workers: Vec<usize>,
  active_tasks: Box<[Option<ActiveTask>]>,
}

impl RenderCoordinator {
  #[must_use]
  pub fn new(config: RenderConfig) -> Self {
    let max_threads = usize::try_from(config.max_threads().get()).expect("u32 fits in usize");
    let available_workers = (0..max_threads).collect();
    let active_tasks = (0..max_threads).map(|_| None).collect::<Vec<_>>().into_boxed_slice();
    Self { config, viewport: None, has_valid_render: false, available_workers, active_tasks }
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

    let changed = self.apply_non_size_command(command);
    if !changed && (self.has_valid_render || self.viewport.is_none()) {
      return BeginCommand::AcknowledgeNoOp { seq };
    }
    self.cancel_active_workers();
    BeginCommand::Drain { batch: PendingBatch::render(seq) }
  }

  pub fn begin_pause(&mut self) -> Option<PendingBatch> {
    if self.is_all_workers_available() {
      return None;
    }
    self.cancel_active_workers();
    Some(PendingBatch::paused())
  }

  pub fn cancel_active_workers(&self) {
    for task in self.active_tasks.iter().flatten() {
      task.control.request_cancel();
    }
  }

  pub fn reclaim_worker(&mut self, worker_id: usize) {
    self.active_tasks[worker_id].take().expect("reclaimed worker must be active");
    self.available_workers.push(worker_id);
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
        batch.should_render = true;
      }
      RenderCommand::SetConfig { config } => {
        self.apply_non_size_command(RenderCommand::SetConfig { config });
        batch.should_render = true;
      }
      command @ (RenderCommand::Pan { .. }
      | RenderCommand::Zoom { .. }
      | RenderCommand::ResetView) => {
        if let Some(size) = batch.pending_space_size.take() {
          self.sync_viewport_space_size(size);
        }
        self.apply_non_size_command(command);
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
    if let Some(size) = batch.pending_space_size {
      self.sync_viewport_space_size(size);
    }

    if !batch.should_render {
      self.has_valid_render = false;
      frame_state.abort_render();
      return Vec::new();
    }
    if self.viewport.is_none() {
      return Vec::new();
    }
    let acknowledged_seq = batch.acknowledged_seq.expect("render batch carries command sequence");
    self.start_render(acknowledged_seq, frame_state)
  }

  #[must_use]
  pub fn complete_worker(
    &mut self,
    worker_id: usize,
    result: RenderResult,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    match result {
      RenderResult::Split { split } => {
        let previous_bounds =
          self.active_tasks[worker_id].as_ref().expect("split worker must be active").bounds;
        let left_bounds = split.left_work.image().bounds();
        let mut assignments = Vec::with_capacity(2);
        assignments.push(self.assign_existing_worker(worker_id, split.left_work));

        let (split_line, remaining_bounds) = match split.right_work {
          Some(right_work) => {
            let target_threads =
              usize::try_from(self.config.thread_count().get()).expect("u32 fits in usize");
            assert!(self.active_count() < target_threads, "split exceeded configured thread_count");
            let right_bounds = right_work.image().bounds();
            let (split_seam, combined_bounds) =
              SplitLine::between_and_union(left_bounds, right_bounds);
            assignments.push(self.assign_new_worker(right_work));
            (Some(split_seam), combined_bounds)
          }
          None => (None, left_bounds),
        };

        self.schedule_splits();
        frame_state.record_split(
          self.active_controls(),
          split_line,
          cropped_regions(previous_bounds, remaining_bounds),
        );
        assignments
      }
      RenderResult::Complete => {
        let completed_bounds =
          self.active_tasks[worker_id].take().expect("completed worker must be active").bounds;
        self.available_workers.push(worker_id);
        if !self.is_all_workers_available() {
          self.schedule_splits();
        }
        frame_state.complete_task(self.active_controls(), completed_bounds);
        Vec::new()
      }
      RenderResult::Yield { work } => {
        let assignment = self.assign_existing_worker(worker_id, *work);
        self.schedule_splits();
        frame_state.refresh_controls(self.active_controls());
        vec![assignment]
      }
      RenderResult::Cancelled => {
        unreachable!("cancelled worker results must be reclaimed during drain")
      }
    }
  }

  #[must_use]
  pub const fn is_all_workers_available(&self) -> bool {
    self.active_count() == 0
  }

  fn schedule_splits(&self) {
    let min_split_samples = PASSES[self.config.passes.last_pass()].samples_per_pixel();
    let mut splits_in_flight =
      self.active_tasks.iter().flatten().filter(|task| task.control.is_splitting()).count();

    let target_threads =
      usize::try_from(self.config.thread_count().get()).expect("u32 fits in usize");
    while self.active_count() + splits_in_flight < target_threads {
      let Some(slowest_task) = self
        .active_tasks
        .iter()
        .flatten()
        .filter(|task| task.control.can_split_above(min_split_samples))
        .max_by_key(|task| task.control.samples_remaining())
      else {
        break;
      };
      // Recreating `TaskControl` on worker assignment makes racing against natural task completion
      // harmless.
      slowest_task.control.request_split();
      splits_in_flight += 1;
    }
  }

  fn sync_viewport_space_size(&mut self, size: Size<u32>) {
    if let Some(viewport) = &mut self.viewport {
      viewport.set_space_size(size);
    } else {
      self.viewport = Some(ViewportState::new_space_only(size));
    }
  }

  fn apply_non_size_command(&mut self, command: RenderCommand) -> bool {
    match command {
      RenderCommand::SetSize { .. } => {
        unreachable!("SetSize is handled in begin_command and apply_queued_command")
      }
      RenderCommand::Pan { offset } => {
        self.update_viewport_space(|space| space.translate(Point::new(-offset.x, -offset.y)))
      }
      RenderCommand::Zoom { center, delta } => {
        self.update_viewport_space(|space| space.zoom(center, -delta * ZOOM_SENSITIVITY))
      }
      RenderCommand::ResetView => {
        self.update_viewport_space(|space| space.set_bounds(INITIAL_BOUNDS))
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
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    frame_state.release_image();
    let viewport = self.viewport.as_mut().expect("render requires initialized viewport");
    let pose = viewport.cartesian_space().pose();
    let image = viewport.acquire_writable_image();
    image.clear_dirty_tiles();
    let (sub_images, initial_splits) = partition_viewport(&image, self.config.thread_count());
    let mut assignments = Vec::with_capacity(sub_images.len());

    for sub_image in sub_images {
      let work = RenderWork::new(sub_image, self.config.strategy, self.config.passes);
      assignments.push(self.assign_new_worker(work));
    }

    self.has_valid_render = true;
    frame_state.start_render(
      RenderStart { image, acknowledged_seq, passes: self.config.passes, viewport_pose: pose },
      self.active_controls(),
      initial_splits,
    );
    assignments
  }

  fn active_controls(&self) -> impl Iterator<Item = Arc<TaskControl>> + '_ {
    self.active_tasks.iter().flatten().map(|task| Arc::clone(&task.control))
  }

  fn assign_new_worker(&mut self, work: RenderWork) -> WorkerAssignment {
    let worker_id = self.available_workers.pop().expect("no available worker");
    assert!(self.active_tasks[worker_id].is_none(), "worker slot already active");
    self.build_assignment(worker_id, work)
  }

  fn assign_existing_worker(&mut self, worker_id: usize, work: RenderWork) -> WorkerAssignment {
    assert!(self.active_tasks[worker_id].is_some(), "worker slot must already be active");
    self.build_assignment(worker_id, work)
  }

  fn build_assignment(&mut self, worker_id: usize, work: RenderWork) -> WorkerAssignment {
    let cartesian_space =
      self.viewport.as_ref().expect("worker task requires initialized viewport").cartesian_space();
    let bounds = work.image().bounds();
    let can_split = bounds.size.area() > 1;
    let control = Arc::new(TaskControl::new(
      work.count_remaining_samples(self.config.passes),
      work.current_pass(),
      can_split,
    ));
    let task = RenderTask {
      config: self.config.clone(),
      work,
      cartesian_space,
      control: Arc::clone(&control),
    };
    self.active_tasks[worker_id] = Some(ActiveTask { control, bounds });
    WorkerAssignment { worker_id, task }
  }

  const fn active_count(&self) -> usize {
    self.active_tasks.len() - self.available_workers.len()
  }
}

#[cfg(test)]
#[path = "coordinator_test.rs"]
mod tests;
