use std::sync::Arc;

use fractal_core::{
  CartesianSpace,
  DIRTY_TILE_SIZE,
  Rect,
  Size,
  SplitEligibility,
  TaskControl,
  ViewTransform,
  ViewportView,
};

use super::config::RenderConfig;
use super::frame::{
  ActiveWorkerEntry,
  FrameState,
  OverlayRect,
  RenderStart,
  cropped_regions,
  union_adjacent_rects,
};
use super::pass::{PASSES, PassMask};
use super::task::{RenderResult, RenderTask, RenderWork};
use super::viewport::{PartitionMode, ViewportState, partition_viewport};

#[derive(Clone, Debug)]
pub enum RenderCommand {
  SetSize { size: Size<u32> },
  TransformView { transform: ViewTransform },
  SetView { view: ViewportView },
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
  task_id: u32,
}

/// Runtime-agnostic work-stealing scheduler and viewport/command coalescing state machine.
#[derive(Debug)]
pub struct RenderCoordinator {
  config: RenderConfig,
  active_stage: PassMask,
  viewport: Option<ViewportState>,
  has_valid_render: bool,
  active_count: usize,
  next_task_id: u32,
  active_tasks: Box<[Option<ActiveTask>]>,
}

impl RenderCoordinator {
  #[must_use]
  pub fn new(config: RenderConfig) -> Self {
    let max_threads = usize::try_from(config.max_threads().get()).expect("u32 fits in usize");
    let active_stage = config.passes.first_stage();
    let active_tasks = (0..max_threads).map(|_| None).collect::<Vec<_>>().into_boxed_slice();
    Self {
      config,
      active_stage,
      viewport: None,
      has_valid_render: false,
      active_count: 0,
      next_task_id: 0,
      active_tasks,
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
    self.active_count -= 1;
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
      command @ (RenderCommand::TransformView { .. }
      | RenderCommand::SetView { .. }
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
        let left_pass = u32::from(split.left_work.current_pass());
        let mut assignments = Vec::with_capacity(2);
        assignments.push(self.assign_existing_worker(worker_id, split.left_work));

        let worker_id_u32 = u32::try_from(worker_id).expect("worker_id fits in u32");
        let (split_pair, remaining_bounds) = match split.right_work {
          Some(right_work) => {
            let target_threads =
              usize::try_from(self.config.thread_count().get()).expect("u32 fits in usize");
            assert!(self.active_count < target_threads, "split exceeded configured thread_count");
            let right_bounds = right_work.image().bounds();
            let right_pass = u32::from(right_work.current_pass());
            let combined_bounds = union_adjacent_rects(left_bounds, right_bounds);
            let right_assignment = self.assign_new_worker(right_work);
            let right_worker_id =
              u32::try_from(right_assignment.worker_id).expect("worker_id fits in u32");
            assignments.push(right_assignment);
            (
              Some([
                OverlayRect::new(worker_id_u32, left_pass, left_bounds),
                OverlayRect::new(right_worker_id, right_pass, right_bounds),
              ]),
              combined_bounds,
            )
          }
          None => (None, left_bounds),
        };

        let is_final_stage = self.config.passes.next_stage(self.active_stage).is_none();
        let cropped = if is_final_stage {
          let last_pass =
            u32::try_from(self.config.passes.last_pass()).expect("pass index fits in u32");
          cropped_regions(previous_bounds, remaining_bounds)
            .map(|rect| rect.map(|bounds| OverlayRect::new(worker_id_u32, last_pass, bounds)))
        } else {
          [None; 4]
        };
        self.schedule_splits();
        frame_state.record_split(self.active_worker_entries(), split_pair, cropped);
        assignments
      }
      RenderResult::Complete => {
        let completed_bounds =
          self.active_tasks[worker_id].take().expect("completed worker must be active").bounds;
        self.active_count -= 1;
        if let Some(next_stage) = self.config.passes.next_stage(self.active_stage) {
          if self.is_all_workers_available() {
            return self.launch_next_stage(next_stage, frame_state);
          }
          self.schedule_splits();
          frame_state.refresh_workers(self.active_worker_entries());
          return Vec::new();
        }
        if !self.is_all_workers_available() {
          self.schedule_splits();
        }
        let worker_id_u32 = u32::try_from(worker_id).expect("worker_id fits in u32");
        let last_pass =
          u32::try_from(self.config.passes.last_pass()).expect("pass index fits in u32");
        frame_state.complete_task(
          self.active_worker_entries(),
          OverlayRect::new(worker_id_u32, last_pass, completed_bounds),
        );
        Vec::new()
      }
      RenderResult::Yield { work } => {
        let assignment = self.assign_existing_worker(worker_id, *work);
        self.schedule_splits();
        frame_state.refresh_workers(self.active_worker_entries());
        vec![assignment]
      }
      RenderResult::Cancelled => {
        unreachable!("cancelled worker results must be reclaimed during drain")
      }
    }
  }

  #[must_use]
  pub const fn is_all_workers_available(&self) -> bool {
    self.active_count == 0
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
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    frame_state.release_image();
    let stage = self.config.passes.first_stage();
    self.active_stage = stage;
    let viewport = self.viewport.as_mut().expect("render requires initialized viewport");
    let pose = viewport.cartesian_space().pose();
    let image = viewport.acquire_writable_image(!stage.includes_full_tile_coarse());
    let partition_mode = if stage.starts_with_coarse_pass() {
      PartitionMode::CoarseTileAligned
    } else {
      PartitionMode::CoarseAlignedWithPixelFallback
    };
    let sub_images = partition_viewport(&image, self.config.thread_count(), partition_mode);
    let mut assignments = Vec::with_capacity(sub_images.len());
    let initial_pass = u32::try_from(stage.first_pass()).expect("pass index fits in u32");
    let record_initial_splits = sub_images.len() > 1;
    let mut initial_splits =
      Vec::with_capacity(if record_initial_splits { sub_images.len() } else { 0 });

    for sub_image in sub_images {
      let bounds = sub_image.bounds();
      let work = RenderWork::new(sub_image, self.config.strategy, stage);
      let assignment = self.assign_new_worker(work);
      if record_initial_splits {
        let worker_id = u32::try_from(assignment.worker_id).expect("worker_id fits in u32");
        initial_splits.push(OverlayRect::new(worker_id, initial_pass, bounds));
      }
      assignments.push(assignment);
    }

    self.has_valid_render = true;
    self.schedule_splits();
    frame_state.start_render(
      RenderStart {
        image,
        acknowledged_seq,
        passes: self.config.passes,
        stage_passes: stage,
        viewport_pose: pose,
      },
      self.active_worker_entries(),
      initial_splits,
    );
    assignments
  }

  fn schedule_splits(&self) {
    let min_split_samples = PASSES[self.active_stage.last_pass()].samples_per_pixel();
    let stage_reaches_unit_step = PASSES[self.active_stage.last_pass()].step == 1;
    let mut splits_in_flight =
      self.active_tasks.iter().flatten().filter(|task| task.control.has_pending_split()).count();

    let target_threads =
      usize::try_from(self.config.thread_count().get()).expect("u32 fits in usize");
    while self.active_count + splits_in_flight < target_threads {
      let Some((task, eligibility)) = self
        .active_tasks
        .iter()
        .flatten()
        .filter_map(|task| {
          let eligibility = task.control.split_eligibility(min_split_samples)?;
          if eligibility == SplitEligibility::CoarseLocked
            && (!stage_reaches_unit_step || task.bounds.size.area() <= 1)
          {
            return None;
          }
          Some((task, eligibility))
        })
        .max_by_key(|(task, eligibility)| (*eligibility, task.control.samples_remaining()))
      else {
        break;
      };
      // Recreating `TaskControl` on worker assignment makes racing against natural task completion
      // harmless; `arm_split_when_fine` promotes a concurrent `enable_split` directly to split.
      match eligibility {
        SplitEligibility::Ready => task.control.request_split(),
        SplitEligibility::CoarseLocked => task.control.arm_split_when_fine(),
      }
      splits_in_flight += 1;
    }
  }

  fn launch_next_stage(
    &mut self,
    next_stage: PassMask,
    frame_state: &mut FrameState,
  ) -> Vec<WorkerAssignment> {
    debug_assert!(
      self.is_all_workers_available(),
      "all workers must finish current stage before launching next stage"
    );
    self.active_stage = next_stage;
    let image =
      self.viewport.as_ref().expect("next stage requires initialized viewport").current_image();
    let sub_images = partition_viewport(
      &image,
      self.config.thread_count(),
      PartitionMode::CoarseAlignedWithPixelFallback,
    );
    let mut assignments = Vec::with_capacity(sub_images.len());
    for sub_image in sub_images {
      let work = RenderWork::new(sub_image, self.config.strategy, next_stage);
      assignments.push(self.assign_new_worker(work));
    }
    frame_state.advance_stage(next_stage, self.active_worker_entries());
    assignments
  }

  fn active_worker_entries(&self) -> impl Iterator<Item = ActiveWorkerEntry> + '_ {
    self.active_tasks.iter().enumerate().filter_map(|(worker_id, slot)| {
      slot.as_ref().map(|task| ActiveWorkerEntry {
        worker_id: u32::try_from(worker_id).expect("worker_id fits in u32"),
        task_id: task.task_id,
        bounds: task.bounds,
        control: Arc::clone(&task.control),
      })
    })
  }

  fn assign_new_worker(&mut self, work: RenderWork) -> WorkerAssignment {
    // Always select the lowest inactive worker slot so active IDs stay compact within
    // `0..thread_count`, supporting lazy high-water web worker spawning and clean `T0..` labels.
    let worker_id =
      self.active_tasks.iter().position(Option::is_none).expect("no available worker");
    let task_id = self.allocate_task_id();
    self.active_count += 1;
    self.build_assignment(worker_id, task_id, work)
  }

  fn assign_existing_worker(&mut self, worker_id: usize, work: RenderWork) -> WorkerAssignment {
    let task_id =
      self.active_tasks[worker_id].as_ref().expect("worker slot must already be active").task_id;
    self.build_assignment(worker_id, task_id, work)
  }

  fn build_assignment(
    &mut self,
    worker_id: usize,
    task_id: u32,
    work: RenderWork,
  ) -> WorkerAssignment {
    let cartesian_space =
      self.viewport.as_ref().expect("worker task requires initialized viewport").cartesian_space();
    let bounds = work.image().bounds();
    let current_pass = work.current_pass();
    let align = if PASSES[usize::from(current_pass)].step > 1 { DIRTY_TILE_SIZE } else { 1 };
    let can_split = work.image().can_split(align);
    let control = Arc::new(TaskControl::new(
      work.count_remaining_samples(self.active_stage),
      current_pass,
      can_split,
    ));
    let mut task_config = self.config.clone();
    task_config.passes = self.active_stage;
    let task =
      RenderTask { config: task_config, work, cartesian_space, control: Arc::clone(&control) };
    self.active_tasks[worker_id] = Some(ActiveTask { control, bounds, task_id });
    WorkerAssignment { worker_id, task }
  }

  const fn allocate_task_id(&mut self) -> u32 {
    let next = self.next_task_id.wrapping_add(1);
    self.next_task_id = if next == 0 { 1 } else { next };
    self.next_task_id
  }
}

#[cfg(test)]
#[path = "coordinator_test/lifecycle_test.rs"]
mod lifecycle_test;
#[cfg(test)]
#[path = "coordinator_test/trace_test.rs"]
mod trace_test;
