use std::collections::VecDeque;
use std::num::NonZeroU32;

use fractal_core::SafeImage;
use proptest::prelude::*;

use super::*;
use crate::render::task::SplitWork;
use crate::render::{PassMask, RenderStrategy};

fn nz(value: u32) -> NonZeroU32 {
  NonZeroU32::new(value).unwrap()
}

fn test_coordinator(max_threads: u32, thread_count: u32) -> RenderCoordinator {
  let mut config = RenderConfig::new(nz(max_threads));
  config.set_thread_count(nz(thread_count));
  let mut coordinator = RenderCoordinator::new(config);
  let mut viewport = ViewportState::new_space_only(Size::new(16, 16));
  drop(viewport.ensure_image());
  coordinator.viewport = Some(viewport);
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
fn schedule_splits_skips_already_splitting_tasks_and_respects_thread_cap() {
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
fn schedule_splits_ignores_single_pixel_and_final_pixel_tasks() {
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
fn render_publishes_initial_splits_and_abort_restarts_on_reconnect_resize() {
  let mut coordinator = test_coordinator(4, 4);
  let mut frame_state = FrameState::new();
  let size = Size::new(16, 16);
  let mut last_idle = None;

  let initial = coordinator.start_render(&mut frame_state);
  assert_eq!(initial.len(), 4);
  let active_snapshot = frame_state.snapshot(size, &mut last_idle).unwrap();
  assert_eq!(active_snapshot.render_id, 1);
  assert_eq!(active_snapshot.splits.len(), 3);

  exec_pause(&mut coordinator, &mut frame_state);
  assert!(frame_state.snapshot(size, &mut last_idle).is_none());

  let restarted_tasks =
    exec_command(&mut coordinator, &mut frame_state, RenderCommand::SetSize { size });
  assert_eq!(restarted_tasks.len(), 4);
  let restarted = frame_state.snapshot(size, &mut last_idle).unwrap();
  assert_eq!(restarted.render_id, 2);
}

#[test]
fn idle_pause_and_reachable_noop_commands_preserve_render() {
  let mut coordinator = test_coordinator(2, 2);
  let mut frame_state = FrameState::new();
  let size = Size::new(16, 16);
  let mut last_idle = None;

  let initial = exec_command(&mut coordinator, &mut frame_state, RenderCommand::SetSize { size });
  assert_eq!(initial.len(), 2);
  assert!(coordinator.begin_command(RenderCommand::ResetView).is_none());
  assert!(coordinator.begin_command(RenderCommand::SetSize { size }).is_none());
  assert_eq!(frame_state.snapshot(size, &mut last_idle).unwrap().render_id, 1);

  for assignment in initial {
    let follow_up =
      coordinator.complete_worker(assignment.worker_id, RenderResult::Complete, &mut frame_state);
    assert!(follow_up.is_empty());
  }
  assert!(coordinator.is_all_workers_available());
  assert_eq!(frame_state.snapshot(size, &mut last_idle).unwrap().render_id, 1);

  assert!(coordinator.begin_pause().is_none());
  assert!(coordinator.begin_command(RenderCommand::SetSize { size }).is_none());

  let mut refreshed_client_last_idle = None;
  let refreshed = frame_state.snapshot(size, &mut refreshed_client_last_idle).unwrap();
  assert_eq!(refreshed.render_id, 1);

  for _ in 0..80 {
    coordinator
      .apply_non_size_command(RenderCommand::Zoom { center: Point::new(4.0, 4.0), delta: -500.0 });
  }
  assert!(
    !coordinator
      .apply_non_size_command(RenderCommand::Zoom { center: Point::new(4.0, 4.0), delta: -500.0 })
  );
  assert!(
    !coordinator.apply_non_size_command(RenderCommand::Pan { offset: Point::new(1.0e16, 0.0) })
  );
}

#[test]
fn cold_connect_and_paused_resize_batches_skip_eager_image_allocations() {
  let mut base_config = RenderConfig::new(nz(2));
  let mut coordinator = RenderCoordinator::new(base_config.clone());
  let mut frame_state = FrameState::new();
  let pre_pan_size = Size::new(20, 12);
  let final_size = Size::new(24, 18);
  let mut last_idle = None;

  // Paused resize batch updates coordinate space without allocating a SafeImage, and subsequent
  // non-size commands allocate at the new size.
  let mut paused_batch =
    coordinator.begin_command(RenderCommand::SetSize { size: Size::new(16, 16) }).unwrap();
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
  let mut paused_resize =
    coordinator.begin_command(RenderCommand::SetSize { size: pre_pan_size }).unwrap();
  paused_resize.pause();
  assert!(coordinator.finish_batch(paused_resize, &mut frame_state).is_empty());
  assert_eq!(coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size), None);
  coordinator.viewport = Some(ViewportState::new_space_only(Size::new(16, 16)));

  base_config.max_iterations = 250;
  let mut batch =
    coordinator.begin_command(RenderCommand::SetSize { size: Size::new(500, 500) }).unwrap();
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

  let viewport = coordinator.viewport.as_ref().unwrap();
  assert_eq!(viewport.allocated_image_size(), Some(final_size));

  let mut expected_space = CartesianSpace::new(Size::new(16, 16), INITIAL_BOUNDS);
  expected_space.set_image_size(pre_pan_size);
  expected_space.translate(Point::new(-4.0, 2.0));
  expected_space.set_image_size(final_size);
  assert_eq!(viewport.cartesian_space(), expected_space);

  let snapshot = frame_state.snapshot(final_size, &mut last_idle).unwrap();
  assert_eq!(snapshot.render_id, 2);
}

#[test]
fn cropped_split_completion_and_cooperative_yield_refresh_controls_and_splits() {
  let mut coordinator = test_coordinator(4, 4);
  coordinator.config.max_iterations = 16;
  let size = Size::new(10, 10);
  let mut viewport = ViewportState::new_space_only(size);
  let image = viewport.ensure_image();
  coordinator.viewport = Some(viewport);
  let mut frame_state = FrameState::new();

  let worker_id = coordinator.available_workers.pop().unwrap();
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
  let first_snapshot = frame_state.snapshot(size, &mut last_idle).unwrap();
  assert_eq!(first_snapshot.splits.len(), 1);
  completed.extend(first_snapshot.completed);

  let first_assignment = queue.pop_front().unwrap();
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
  let post_yield_snap = frame_state.snapshot(size, &mut last_idle).unwrap();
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

  let mut coverage = vec![0_u8; usize::try_from(size.area()).unwrap()];
  for rect in completed {
    for y in rect.origin.y..(rect.origin.y + rect.size.height) {
      for x in rect.origin.x..(rect.origin.x + rect.size.width) {
        coverage[(y * size.width + x) as usize] += 1;
      }
    }
  }
  assert!(coverage.into_iter().all(|count| count == 1));
}

#[derive(Clone, Copy, Debug)]
enum CoordTraceOp {
  Pan { dx: f64, dy: f64 },
  Pause,
  ResetView,
  SetSize { width: u32, height: u32 },
  StepWorker { force_yield: bool },
  Zoom { delta: f64 },
}

fn coord_trace_op_strategy() -> impl Strategy<Value = CoordTraceOp> {
  prop_oneof![
    (4_u32..=12, 4_u32..=12).prop_map(|(width, height)| CoordTraceOp::SetSize { width, height }),
    (-10.0_f64..=10.0, -10.0_f64..=10.0).prop_map(|(dx, dy)| CoordTraceOp::Pan { dx, dy }),
    (-120.0_f64..=120.0).prop_map(|delta| CoordTraceOp::Zoom { delta }),
    Just(CoordTraceOp::ResetView),
    Just(CoordTraceOp::Pause),
    any::<bool>().prop_map(|force_yield| CoordTraceOp::StepWorker { force_yield }),
  ]
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(16))]

  #[test]
  fn prop_coordinator_stateful_trace_conserves_workers_and_matches_scanline_oracle(
    max_threads in 1_u32..=4,
    ops in proptest::collection::vec(coord_trace_op_strategy(), 1..=16),
  ) {
    let mut base_config = RenderConfig::new(nz(max_threads));
    base_config.max_iterations = 8;
    base_config.strategy = RenderStrategy::Scanline;
    base_config.passes = PassMask::try_new(1 << 5).unwrap();

    let mut coordinator = RenderCoordinator::new(base_config);
    let mut frame_state = FrameState::new();
    let mut queue: VecDeque<WorkerAssignment> = VecDeque::new();
    let mut last_render_id = 0_u32;
    let mut last_idle = None;

    for op in ops {
      match op {
        CoordTraceOp::SetSize { width, height } => {
          if let Some(batch) =
            coordinator.begin_command(RenderCommand::SetSize { size: Size::new(width, height) })
          {
            queue.clear();
            drain_active_workers(&mut coordinator);
            queue.extend(coordinator.finish_batch(batch, &mut frame_state));
          }
        }
        CoordTraceOp::Pan { dx, dy } => {
          if let Some(batch) =
            coordinator.begin_command(RenderCommand::Pan { offset: Point::new(dx, dy) })
          {
            queue.clear();
            drain_active_workers(&mut coordinator);
            queue.extend(coordinator.finish_batch(batch, &mut frame_state));
          }
        }
        CoordTraceOp::Zoom { delta } => {
          if let Some(batch) = coordinator
            .begin_command(RenderCommand::Zoom { center: Point::new(2.0, 2.0), delta })
          {
            queue.clear();
            drain_active_workers(&mut coordinator);
            queue.extend(coordinator.finish_batch(batch, &mut frame_state));
          }
        }
        CoordTraceOp::ResetView => {
          if let Some(batch) = coordinator.begin_command(RenderCommand::ResetView) {
            queue.clear();
            drain_active_workers(&mut coordinator);
            queue.extend(coordinator.finish_batch(batch, &mut frame_state));
          }
        }
        CoordTraceOp::Pause => {
          if let Some(batch) = coordinator.begin_pause() {
            queue.clear();
            drain_active_workers(&mut coordinator);
            let assignments = coordinator.finish_batch(batch, &mut frame_state);
            prop_assert!(assignments.is_empty());
            prop_assert!(coordinator.is_all_workers_available());
          }
        }
        CoordTraceOp::StepWorker { force_yield } => {
          if let Some(assignment) = queue.pop_front() {
            let result = if force_yield {
              RenderResult::Yield { work: Box::new(assignment.task.work) }
            } else {
              assignment.task.run()
            };
            queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
          }
        }
      }

      let active_count = coordinator.active_tasks.iter().filter(|slot| slot.is_some()).count();
      prop_assert_eq!(coordinator.available_workers.len() + active_count, max_threads as usize);
      if let Some(size) = coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size)
        && let Some(snap) = frame_state.snapshot(size, &mut last_idle)
      {
        prop_assert!(snap.render_id >= last_render_id);
        last_render_id = snap.render_id;
      }
    }

    // Drive any remaining queued tasks to completion and confirm pixel parity with a fresh
    // Scanline reference render of the final viewport state.
    while let Some(assignment) = queue.pop_front() {
      let result = assignment.task.run();
      queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
    }
    prop_assert!(coordinator.is_all_workers_available());

    if let Some(viewport) = coordinator.viewport.as_ref()
      && let Some(size) = viewport.allocated_image_size()
      && let Some(snap) = frame_state.snapshot(size, &mut None)
    {
      let actual_pixels: Vec<u32> = snap.image.pixels().collect();
      let ref_image = Arc::new(SafeImage::new(size));
      let ref_work = RenderWork::new(
        ref_image.as_view(),
        RenderStrategy::Scanline,
        coordinator.config.passes,
      );
      let ref_control = Arc::new(TaskControl::new(
        ref_work.count_remaining_samples(coordinator.config.passes),
        false,
      ));
      let mut ref_cfg = coordinator.config.clone();
      ref_cfg.strategy = RenderStrategy::Scanline;
      let ref_result = RenderTask {
        config: ref_cfg,
        work: ref_work,
        cartesian_space: viewport.cartesian_space(),
        control: ref_control,
      }
      .run();
      prop_assert!(matches!(ref_result, RenderResult::Complete));
      prop_assert_eq!(actual_pixels, ref_image.pixels().collect::<Vec<_>>());
    }
  }
}
