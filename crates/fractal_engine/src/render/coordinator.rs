use std::sync::Arc;

use fractal_core::{CartesianSpace, Point, Rect, Size, TaskControl};

use super::config::RenderConfig;
use super::frame::{FrameState, SplitLine, cropped_regions};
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

/// Coalesces resize, camera, config, and pause bursts while in-flight workers drain after
/// cancellation.
#[derive(Debug)]
#[must_use]
pub struct PendingBatch {
  pending_space_size: Option<Size<u32>>,
  should_render: bool,
}

impl PendingBatch {
  pub const fn pause(&mut self) {
    self.should_render = false;
  }

  const fn from_size(size: Size<u32>) -> Self {
    Self { pending_space_size: Some(size), should_render: true }
  }

  const fn render() -> Self {
    Self { pending_space_size: None, should_render: true }
  }

  const fn paused() -> Self {
    Self { pending_space_size: None, should_render: false }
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

  pub fn begin_command(&mut self, command: RenderCommand) -> Option<PendingBatch> {
    if let RenderCommand::SetSize { size } = command {
      if self.has_valid_render
        && self.viewport.as_ref().and_then(ViewportState::allocated_image_size) == Some(size)
      {
        return None;
      }
      self.cancel_active_workers();
      return Some(PendingBatch::from_size(size));
    }

    let changed = self.apply_non_size_command(command);
    if !changed && (self.has_valid_render || self.viewport.is_none()) {
      return None;
    }
    self.cancel_active_workers();
    Some(PendingBatch::render())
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

  pub fn apply_queued_command(&mut self, batch: &mut PendingBatch, command: RenderCommand) {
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

  #[expect(
    clippy::needless_pass_by_value,
    reason = "consumes PendingBatch so each batch finishes at most once"
  )]
  #[must_use]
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
    self.start_render(frame_state)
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

  fn start_render(&mut self, frame_state: &mut FrameState) -> Vec<WorkerAssignment> {
    let image =
      self.viewport.as_mut().expect("render requires initialized viewport").ensure_image();
    let (sub_images, initial_splits) = partition_viewport(&image, self.config.thread_count());
    let mut assignments = Vec::with_capacity(sub_images.len());

    for sub_image in sub_images {
      let work = RenderWork::new(sub_image, self.config.strategy, self.config.passes);
      assignments.push(self.assign_new_worker(work));
    }

    self.has_valid_render = true;
    frame_state.start_render(image, self.active_controls(), initial_splits);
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
    let control =
      Arc::new(TaskControl::new(work.count_remaining_samples(self.config.passes), can_split));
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
mod tests {
  use std::collections::VecDeque;
  use std::num::NonZeroU32;

  use super::*;
  use crate::render::task::SplitWork;

  fn nz(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).expect("non-zero thread count")
  }

  fn test_coordinator(max_threads: u32, thread_count: u32) -> RenderCoordinator {
    let mut config = RenderConfig::new(nz(max_threads));
    config.set_thread_count(nz(thread_count));
    let mut coordinator = RenderCoordinator::new(config);
    coordinator.viewport = Some(ViewportState::new_with_image(Size::new(16, 16)));
    coordinator
  }

  fn insert_active_task(
    coordinator: &mut RenderCoordinator,
    worker_id: usize,
    control: Arc<TaskControl>,
  ) {
    coordinator.available_workers.retain(|&id| id != worker_id);
    coordinator.active_tasks[worker_id] =
      Some(ActiveTask { control, bounds: Rect::new(Point::new(0, 0), Size::new(16, 16)) });
  }

  fn drain_active_workers(coordinator: &mut RenderCoordinator) {
    let active_ids: Vec<usize> = coordinator
      .active_tasks
      .iter()
      .enumerate()
      .filter_map(|(id, slot)| slot.as_ref().map(|_| id))
      .collect();
    for id in active_ids {
      coordinator.reclaim_worker(id);
    }
  }

  fn exec_command(
    coordinator: &mut RenderCoordinator,
    frame_state: &mut FrameState,
    command: RenderCommand,
  ) -> Vec<WorkerAssignment> {
    let Some(batch) = coordinator.begin_command(command) else {
      return Vec::new();
    };
    drain_active_workers(coordinator);
    coordinator.finish_batch(batch, frame_state)
  }

  fn exec_pause(coordinator: &mut RenderCoordinator, frame_state: &mut FrameState) {
    let Some(batch) = coordinator.begin_pause() else {
      return;
    };
    drain_active_workers(coordinator);
    let assignments = coordinator.finish_batch(batch, frame_state);
    assert!(assignments.is_empty());
  }

  #[test]
  fn test_schedule_splits_skips_already_splitting_tasks_and_respects_thread_cap() {
    let mut coordinator = test_coordinator(4, 4);

    let control_0 = Arc::new(TaskControl::new(1_000, true));
    let control_1 = Arc::new(TaskControl::new(500, true));
    insert_active_task(&mut coordinator, 0, Arc::clone(&control_0));
    insert_active_task(&mut coordinator, 1, Arc::clone(&control_1));

    coordinator.schedule_splits();
    assert!(control_0.is_splitting());
    assert!(control_1.is_splitting());

    let control_2 = Arc::new(TaskControl::new(9_000, true));
    insert_active_task(&mut coordinator, 2, Arc::clone(&control_2));
    coordinator.schedule_splits();
    assert!(!control_2.is_splitting());
  }

  #[test]
  fn test_schedule_splits_ignores_single_pixel_and_final_pixel_tasks() {
    let mut coordinator = test_coordinator(4, 4);

    let single_pixel = Arc::new(TaskControl::new(10_000, false));
    let final_pixel = Arc::new(TaskControl::new(
      PASSES[coordinator.config.passes.last_pass()].samples_per_pixel(),
      true,
    ));
    insert_active_task(&mut coordinator, 0, Arc::clone(&single_pixel));
    insert_active_task(&mut coordinator, 1, Arc::clone(&final_pixel));

    coordinator.schedule_splits();
    assert!(!single_pixel.is_splitting());
    assert!(!final_pixel.is_splitting());
  }

  #[test]
  fn test_render_publishes_initial_splits_and_abort_restarts_on_reconnect_resize() {
    let mut coordinator = test_coordinator(4, 4);
    let mut frame_state = FrameState::new();
    let size = Size::new(16, 16);
    let mut last_idle = None;

    let initial = coordinator.start_render(&mut frame_state);
    assert_eq!(initial.len(), 4);
    let active_snapshot = frame_state.snapshot(size, &mut last_idle).expect("snapshot");
    assert_eq!(active_snapshot.render_id, 1);
    assert_eq!(active_snapshot.splits.len(), 3);

    exec_pause(&mut coordinator, &mut frame_state);
    assert!(frame_state.snapshot(size, &mut last_idle).is_none());

    let restarted_tasks =
      exec_command(&mut coordinator, &mut frame_state, RenderCommand::SetSize { size });
    assert_eq!(restarted_tasks.len(), 4);
    let restarted = frame_state.snapshot(size, &mut last_idle).expect("restarted");
    assert_eq!(restarted.render_id, 2);
  }

  #[test]
  fn test_idle_pause_and_reachable_noop_commands_preserve_render() {
    let mut coordinator = test_coordinator(2, 2);
    let mut frame_state = FrameState::new();
    let size = Size::new(16, 16);
    let mut last_idle = None;

    let initial = exec_command(&mut coordinator, &mut frame_state, RenderCommand::SetSize { size });
    assert_eq!(initial.len(), 2);
    assert!(coordinator.begin_command(RenderCommand::ResetView).is_none());
    assert!(coordinator.begin_command(RenderCommand::SetSize { size }).is_none());
    assert_eq!(frame_state.snapshot(size, &mut last_idle).expect("snapshot").render_id, 1);

    for assignment in initial {
      let follow_up =
        coordinator.complete_worker(assignment.worker_id, RenderResult::Complete, &mut frame_state);
      assert!(follow_up.is_empty());
    }
    assert!(coordinator.is_all_workers_available());
    assert_eq!(frame_state.snapshot(size, &mut last_idle).expect("idle snapshot").render_id, 1);

    assert!(coordinator.begin_pause().is_none());
    assert!(coordinator.begin_command(RenderCommand::SetSize { size }).is_none());

    let mut refreshed_client_last_idle = None;
    let refreshed = frame_state
      .snapshot(size, &mut refreshed_client_last_idle)
      .expect("refreshed client reuses render");
    assert_eq!(refreshed.render_id, 1);

    for _ in 0..80 {
      let _ = coordinator.apply_non_size_command(RenderCommand::Zoom {
        center: Point::new(4.0, 4.0),
        delta: -500.0,
      });
    }
    assert!(
      !coordinator.apply_non_size_command(RenderCommand::Zoom {
        center: Point::new(4.0, 4.0),
        delta: -500.0
      })
    );
    assert!(
      !coordinator.apply_non_size_command(RenderCommand::Pan { offset: Point::new(1.0e16, 0.0) })
    );
  }

  #[test]
  fn test_cold_connect_and_paused_resize_batches_skip_eager_image_allocations() {
    let mut base_config = RenderConfig::new(nz(2));
    let mut coordinator = RenderCoordinator::new(base_config.clone());
    let mut frame_state = FrameState::new();
    let pre_pan_size = Size::new(20, 12);
    let final_size = Size::new(24, 18);
    let mut last_idle = None;

    // Paused resize batch updates coordinate space without allocating a SafeImage, and subsequent
    // non-size commands allocate at the new size.
    let mut paused_batch = coordinator
      .begin_command(RenderCommand::SetSize { size: Size::new(16, 16) })
      .expect("initial batch");
    paused_batch.pause();
    assert!(coordinator.finish_batch(paused_batch, &mut frame_state).is_empty());
    assert_eq!(coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size), None);

    let reset_after_pause =
      exec_command(&mut coordinator, &mut frame_state, RenderCommand::ResetView);
    assert_eq!(reset_after_pause.len(), 1);
    assert_eq!(
      coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size),
      Some(Size::new(16, 16))
    );
    for assignment in reset_after_pause {
      coordinator.reclaim_worker(assignment.worker_id);
    }

    // Paused resize after an allocated render clears the stale 16x16 SafeImage so a later ResetView
    // renders at 20x12.
    let mut paused_resize = coordinator
      .begin_command(RenderCommand::SetSize { size: pre_pan_size })
      .expect("paused resize");
    paused_resize.pause();
    assert!(coordinator.finish_batch(paused_resize, &mut frame_state).is_empty());
    assert_eq!(coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size), None);
    coordinator.viewport = Some(ViewportState::new_space_only(Size::new(16, 16)));

    base_config.max_iterations = 250;
    let mut batch = coordinator
      .begin_command(RenderCommand::SetSize { size: Size::new(500, 500) })
      .expect("resize batch");
    coordinator
      .apply_queued_command(&mut batch, RenderCommand::SetSize { size: Size::new(1_000, 10) });
    coordinator
      .apply_queued_command(&mut batch, RenderCommand::SetConfig { config: base_config.clone() });
    coordinator.apply_queued_command(&mut batch, RenderCommand::SetSize { size: pre_pan_size });
    coordinator
      .apply_queued_command(&mut batch, RenderCommand::Pan { offset: Point::new(4.0, -2.0) });
    assert_eq!(coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size), None);
    coordinator
      .apply_queued_command(&mut batch, RenderCommand::SetSize { size: Size::new(10, 1_000) });
    coordinator.apply_queued_command(&mut batch, RenderCommand::SetSize { size: final_size });

    let assignments = coordinator.finish_batch(batch, &mut frame_state);
    assert_eq!(assignments.len(), 1);
    assert_eq!(coordinator.config.max_iterations, 250);
    assert!(coordinator.begin_command(RenderCommand::SetConfig { config: base_config }).is_none());

    let viewport = coordinator.viewport.as_ref().expect("viewport initialized");
    assert_eq!(viewport.allocated_image_size(), Some(final_size));

    let mut expected_space = CartesianSpace::new(Size::new(16, 16), INITIAL_BOUNDS);
    expected_space.set_image_size(pre_pan_size);
    expected_space.translate(Point::new(-4.0, 2.0));
    expected_space.set_image_size(final_size);
    assert_eq!(viewport.cartesian_space(), expected_space);

    let snapshot = frame_state.snapshot(final_size, &mut last_idle).expect("snapshot");
    assert_eq!(snapshot.render_id, 2);
  }

  #[test]
  fn test_cropped_split_completion_and_cooperative_yield_refresh_controls_and_splits() {
    let mut coordinator = test_coordinator(4, 4);
    coordinator.config.max_iterations = 16;
    let size = Size::new(10, 10);
    coordinator.viewport = Some(ViewportState::new_with_image(size));
    let image =
      Arc::clone(coordinator.viewport.as_ref().and_then(ViewportState::image).expect("image"));
    let mut frame_state = FrameState::new();

    let worker_id = coordinator.available_workers.pop().expect("worker 0");
    let control = Arc::new(TaskControl::new(100, true));
    coordinator.active_tasks[worker_id] =
      Some(ActiveTask { control: Arc::clone(&control), bounds: Rect::new(Point::new(0, 0), size) });
    frame_state.start_render(Arc::clone(&image), [control], Vec::new());

    let cropped = image.as_view().crop(Rect::new(Point::new(2, 4), Size::new(8, 6)));
    let (left_view, right_view) = cropped.split_vertically();
    let split = SplitWork {
      left_work: RenderWork::new(left_view, coordinator.config.strategy, coordinator.config.passes),
      right_work: Some(RenderWork::new(
        right_view,
        coordinator.config.strategy,
        coordinator.config.passes,
      )),
    };
    let mut queue: VecDeque<WorkerAssignment> = coordinator
      .complete_worker(worker_id, RenderResult::Split { split: Box::new(split) }, &mut frame_state)
      .into();

    let mut completed = Vec::new();
    let mut last_idle = None;
    let first_snapshot = frame_state.snapshot(size, &mut last_idle).expect("snap");
    assert_eq!(first_snapshot.splits.len(), 1);
    completed.extend(first_snapshot.completed);

    let first_assignment = queue.pop_front().expect("first assignment");
    let yielded = first_assignment.task.work;
    let resumed = coordinator.complete_worker(
      first_assignment.worker_id,
      RenderResult::Yield { work: Box::new(yielded) },
      &mut frame_state,
    );
    assert_eq!(resumed.len(), 1);
    // `complete_worker(Yield)` must re-arm `schedule_splits()` when idle threads exist and refresh
    // `FrameState` controls.
    assert!(resumed[0].task.control.is_splitting());
    resumed[0].task.control.set_current_pixel(Point::new(3, 5));
    let post_yield_snap = frame_state.snapshot(size, &mut last_idle).expect("post-yield snapshot");
    assert!(post_yield_snap.cursors.contains(&Point::new(3, 5)));
    queue.extend(resumed);

    while let Some(assignment) = queue.pop_front() {
      let result = assignment.task.run();
      queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
      if let Some(snapshot) = frame_state.snapshot(size, &mut last_idle) {
        completed.extend(snapshot.completed);
      }
    }
    assert!(coordinator.is_all_workers_available());

    let mut coverage = vec![0_u8; usize::try_from(size.area()).expect("area fits")];
    for rect in completed {
      for y in rect.origin.y..(rect.origin.y + rect.size.height) {
        for x in rect.origin.x..(rect.origin.x + rect.size.width) {
          coverage[(y * size.width + x) as usize] += 1;
        }
      }
    }
    assert!(coverage.into_iter().all(|count| count == 1));
  }
}
