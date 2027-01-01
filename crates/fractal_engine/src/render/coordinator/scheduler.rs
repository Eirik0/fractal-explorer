use std::sync::Arc;

use fractal_core::{
  CartesianSpace,
  DIRTY_TILE_SIZE,
  Rect,
  SafeImage,
  SplitEligibility,
  TaskControl,
};

use super::command::WorkerAssignment;
use crate::render::config::RenderConfig;
use crate::render::frame::{ActiveWorkerEntry, OverlayRect, union_adjacent_rects};
use crate::render::pass::{PASSES, PassMask};
use crate::render::task::{RenderTask, RenderWork, SplitWork};
use crate::render::viewport::{PartitionMode, partition_regions};

/// Immutable render parameters needed to wrap a [`RenderWork`] into a [`WorkerAssignment`].
#[derive(Clone, Copy)]
pub(super) struct StageDispatch<'a> {
  pub(super) config: &'a RenderConfig,
  pub(super) active_stage: PassMask,
  pub(super) cartesian_space: CartesianSpace,
}

/// Assignments and geometry produced when an active worker splits its region.
pub(super) struct SplitOutcome {
  pub(super) assignments: Vec<WorkerAssignment>,
  pub(super) split_pair: Option<[OverlayRect; 2]>,
  pub(super) previous_bounds: Rect<u32>,
  pub(super) remaining_bounds: Rect<u32>,
}

#[derive(Debug)]
struct ActiveTask {
  control: Arc<TaskControl>,
  bounds: Rect<u32>,
  task_id: u32,
}

/// Manages active worker slots, queued stage regions, and work-stealing split requests for
/// [`crate::render::RenderCoordinator`].
#[derive(Debug)]
pub(super) struct WorkerScheduler {
  pending_regions: Vec<Rect<u32>>,
  active_count: usize,
  next_task_id: u32,
  active_tasks: Box<[Option<ActiveTask>]>,
}

impl WorkerScheduler {
  #[must_use]
  pub(super) fn new(max_threads: usize) -> Self {
    let active_tasks = (0..max_threads).map(|_| None).collect::<Vec<_>>().into_boxed_slice();
    Self { pending_regions: Vec::new(), active_count: 0, next_task_id: 0, active_tasks }
  }

  pub(super) fn cancel_active_workers(&self) {
    for task in self.active_tasks.iter().flatten() {
      task.control.request_cancel();
    }
  }

  pub(super) fn reclaim_worker(&mut self, worker_id: usize) {
    let _task = self.active_tasks[worker_id].take().expect("reclaimed worker must be active");
    self.active_count -= 1;
  }

  pub(super) fn take_completed_bounds(&mut self, worker_id: usize) -> Rect<u32> {
    let bounds =
      self.active_tasks[worker_id].take().expect("completed worker must be active").bounds;
    self.active_count -= 1;
    bounds
  }

  pub(super) fn clear_pending_regions(&mut self) {
    self.pending_regions.clear();
  }

  pub(super) fn dispatch_stage(
    &mut self,
    image: &Arc<SafeImage>,
    regions: &[Rect<u32>],
    dispatch: StageDispatch<'_>,
  ) -> Vec<WorkerAssignment> {
    let partition_mode = if dispatch.active_stage.starts_with_coarse_pass() {
      PartitionMode::CoarseTileAligned
    } else {
      PartitionMode::CoarseAlignedWithPixelFallback
    };
    let (sub_images, queued) =
      partition_regions(image, regions, dispatch.config.thread_count(), partition_mode);
    self.pending_regions = queued;

    let mut assignments = Vec::with_capacity(sub_images.len());
    for sub_image in sub_images {
      let work = RenderWork::new(sub_image, dispatch.config.strategy, dispatch.active_stage);
      assignments.push(self.assign_new_worker(work, dispatch));
    }
    self.schedule_splits(dispatch.active_stage, dispatch.config.thread_count().get());
    assignments
  }

  pub(super) fn apply_split(
    &mut self,
    worker_id: usize,
    split: SplitWork,
    dispatch: StageDispatch<'_>,
  ) -> SplitOutcome {
    let previous_bounds =
      self.active_tasks[worker_id].as_ref().expect("split worker must be active").bounds;
    let left_bounds = split.left_work.image().bounds();
    let left_pass = u32::from(split.left_work.current_pass());
    let mut assignments = Vec::with_capacity(2);
    assignments.push(self.assign_existing_worker(worker_id, split.left_work, dispatch));

    let worker_id_u32 = u32::try_from(worker_id).expect("worker_id fits in u32");
    let (split_pair, remaining_bounds) = match split.right_work {
      Some(right_work) => {
        let target_threads =
          usize::try_from(dispatch.config.thread_count().get()).expect("u32 fits in usize");
        assert!(self.active_count < target_threads, "split exceeded configured thread_count");
        let right_bounds = right_work.image().bounds();
        let right_pass = u32::from(right_work.current_pass());
        let combined_bounds = union_adjacent_rects(left_bounds, right_bounds);
        let right_assignment = self.assign_new_worker(right_work, dispatch);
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

    self.schedule_splits(dispatch.active_stage, dispatch.config.thread_count().get());
    SplitOutcome { assignments, split_pair, previous_bounds, remaining_bounds }
  }

  pub(super) fn resume_yield(
    &mut self,
    worker_id: usize,
    work: RenderWork,
    dispatch: StageDispatch<'_>,
  ) -> WorkerAssignment {
    let assignment = self.assign_existing_worker(worker_id, work, dispatch);
    self.schedule_splits(dispatch.active_stage, dispatch.config.thread_count().get());
    assignment
  }

  pub(super) fn assign_next_pending(
    &mut self,
    image: &Arc<SafeImage>,
    dispatch: StageDispatch<'_>,
  ) -> Option<WorkerAssignment> {
    let next_rect = self.pending_regions.pop()?;
    let work = RenderWork::new(
      image.as_view().crop(next_rect),
      dispatch.config.strategy,
      dispatch.active_stage,
    );
    let assignment = self.assign_new_worker(work, dispatch);
    self.schedule_splits(dispatch.active_stage, dispatch.config.thread_count().get());
    Some(assignment)
  }

  pub(super) fn schedule_splits(&self, active_stage: PassMask, thread_count: u32) {
    if !self.pending_regions.is_empty() {
      return;
    }
    let min_split_samples = PASSES[active_stage.last_pass()].samples_per_pixel();
    let stage_reaches_unit_step = PASSES[active_stage.last_pass()].step == 1;
    let mut splits_in_flight =
      self.active_tasks.iter().flatten().filter(|task| task.control.has_pending_split()).count();

    let target_threads = usize::try_from(thread_count).expect("u32 fits in usize");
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

  #[must_use]
  pub(super) const fn is_all_workers_available(&self) -> bool {
    self.active_count == 0
  }

  #[must_use]
  pub(super) fn pending_regions(&self) -> &[Rect<u32>] {
    &self.pending_regions
  }

  pub(super) fn active_worker_entries(&self) -> impl Iterator<Item = ActiveWorkerEntry> + '_ {
    self.active_tasks.iter().enumerate().filter_map(|(worker_id, slot)| {
      slot.as_ref().map(|task| ActiveWorkerEntry {
        worker_id: u32::try_from(worker_id).expect("worker_id fits in u32"),
        task_id: task.task_id,
        bounds: task.bounds,
        control: Arc::clone(&task.control),
      })
    })
  }

  fn assign_new_worker(
    &mut self,
    work: RenderWork,
    dispatch: StageDispatch<'_>,
  ) -> WorkerAssignment {
    // Always select the lowest inactive worker slot so active IDs stay compact within
    // `0..thread_count`, supporting lazy high-water web worker spawning and clean `T0..` labels.
    let worker_id =
      self.active_tasks.iter().position(Option::is_none).expect("no available worker");
    let task_id = self.allocate_task_id();
    self.active_count += 1;
    self.build_assignment(worker_id, task_id, work, dispatch)
  }

  fn assign_existing_worker(
    &mut self,
    worker_id: usize,
    work: RenderWork,
    dispatch: StageDispatch<'_>,
  ) -> WorkerAssignment {
    let task_id =
      self.active_tasks[worker_id].as_ref().expect("worker slot must already be active").task_id;
    self.build_assignment(worker_id, task_id, work, dispatch)
  }

  fn build_assignment(
    &mut self,
    worker_id: usize,
    task_id: u32,
    work: RenderWork,
    dispatch: StageDispatch<'_>,
  ) -> WorkerAssignment {
    let bounds = work.image().bounds();
    let current_pass = work.current_pass();
    let align = if PASSES[usize::from(current_pass)].step > 1 { DIRTY_TILE_SIZE } else { 1 };
    let can_split = work.image().can_split(align);
    let control = Arc::new(TaskControl::new(
      work.count_remaining_samples(dispatch.active_stage),
      current_pass,
      can_split,
    ));
    let mut task_config = dispatch.config.clone();
    task_config.passes = dispatch.active_stage;
    let task = RenderTask {
      config: task_config,
      work,
      cartesian_space: dispatch.cartesian_space,
      control: Arc::clone(&control),
    };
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
#[path = "scheduler_test.rs"]
mod tests;
