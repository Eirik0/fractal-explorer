use std::collections::VecDeque;
use std::num::NonZeroU32;

use fractal_core::{Point, ViewportPose};

use super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;
use crate::fractals::{Fractal, Julia};
use crate::render::task::SplitWork;
use crate::render::{FrameCursor, PassMask};

fn non_zero(value: u32) -> NonZeroU32 {
  NonZeroU32::new(value).unwrap()
}

fn default_space(size: Size<u32>, fractal: Fractal) -> CartesianSpace {
  CartesianSpace::from_view(size, fractal.default_view())
}

fn test_coordinator(max_threads: u32, thread_count: u32) -> RenderCoordinator {
  let mut config = RenderConfig::new(non_zero(max_threads));
  config.set_thread_count(non_zero(thread_count));
  let default_view = config.fractal.default_view();
  let mut coordinator = RenderCoordinator::new(config);
  let mut viewport = ViewportState::new_space_only(Size::new(128, 128), default_view);
  drop(viewport.acquire_writable_image(false));
  coordinator.viewport = Some(viewport);
  coordinator
}

fn insert_active_task_with_size(
  coordinator: &mut RenderCoordinator,
  worker_id: usize,
  size: Size<u32>,
  control: Arc<TaskControl>,
) {
  let task_id = coordinator.allocate_task_id();
  assert!(coordinator.active_tasks[worker_id].is_none());
  coordinator.active_count += 1;
  coordinator.active_tasks[worker_id] =
    Some(ActiveTask { control, bounds: Rect::new(Point::new(0, 0), size), task_id });
}

fn insert_active_task(
  coordinator: &mut RenderCoordinator,
  worker_id: usize,
  control: Arc<TaskControl>,
) {
  insert_active_task_with_size(coordinator, worker_id, Size::new(16, 16), control);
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
  seq: u32,
  command: RenderCommand,
) -> Vec<WorkerAssignment> {
  match coordinator.begin_command(seq, command) {
    BeginCommand::AcknowledgeNoOp { seq } => {
      frame_state.acknowledge_seq(seq);
      Vec::new()
    }
    BeginCommand::Drain { batch } => {
      drain_active_workers(coordinator);
      coordinator.finish_batch(batch, frame_state)
    }
  }
}

fn exec_pause(coordinator: &mut RenderCoordinator, frame_state: &mut FrameState) {
  let Some(batch) = coordinator.begin_pause() else {
    return;
  };
  drain_active_workers(coordinator);
  let assignments = coordinator.finish_batch(batch, frame_state);
  assert!(assignments.is_empty());
}

fn advance_first_pass(assignments: &[WorkerAssignment]) {
  for assignment in assignments {
    assignment.task.control.set_current_pass(1);
  }
}

#[test]
fn schedule_splits_skips_already_splitting_tasks_and_respects_thread_cap() {
  let mut coordinator = test_coordinator(4, 4);

  let control_0 = Arc::new(TaskControl::new(1_000, 0, true));
  let control_1 = Arc::new(TaskControl::new(500, 0, true));
  insert_active_task(&mut coordinator, 0, Arc::clone(&control_0));
  insert_active_task(&mut coordinator, 1, Arc::clone(&control_1));

  coordinator.schedule_splits();
  assert!(control_0.has_pending_split());
  assert!(control_1.has_pending_split());

  let control_2 = Arc::new(TaskControl::new(9_000, 0, true));
  insert_active_task(&mut coordinator, 2, Arc::clone(&control_2));
  coordinator.schedule_splits();
  assert!(!control_2.has_pending_split());
}

#[test]
fn schedule_splits_arms_coarse_stragglers_after_ready_tasks_and_skips_indivisible_cases() {
  let mut coordinator = test_coordinator(4, 3);
  let pass_1x_index = u8::try_from(pass_mask(1, 1).first_pass()).unwrap();
  let ready_small = Arc::new(TaskControl::new(200, pass_1x_index, true));
  let coarse_big = Arc::new(TaskControl::new(10_000, 0, false));
  insert_active_task(&mut coordinator, 0, Arc::clone(&ready_small));
  insert_active_task(&mut coordinator, 1, Arc::clone(&coarse_big));
  // One idle slot splits the already-ready task before arming a coarse straggler.
  coordinator.schedule_splits();
  assert!(ready_small.has_pending_split() && ready_small.is_interrupted());
  assert!(!coarse_big.has_pending_split());

  // With a 2nd idle slot, the larger coarse straggler is armed while single-pixel and final-pixel
  // tasks are skipped.
  let mut coord = test_coordinator(4, 4);
  let single_pixel = Arc::new(TaskControl::new(10_000, 0, false));
  let final_pixel = Arc::new(TaskControl::new(
    PASSES[coord.active_stage.last_pass()].samples_per_pixel(),
    pass_1x_index,
    true,
  ));
  let coarse_small = Arc::new(TaskControl::new(500, 0, false));
  insert_active_task_with_size(&mut coord, 0, Size::new(1, 1), Arc::clone(&single_pixel));
  insert_active_task(&mut coord, 1, Arc::clone(&final_pixel));
  insert_active_task(&mut coord, 2, Arc::clone(&coarse_small));
  coord.schedule_splits();
  assert!(!single_pixel.has_pending_split());
  assert!(!final_pixel.has_pending_split());
  assert!(coarse_small.has_pending_split() && !coarse_small.is_interrupted());

  // Largest coarse straggler wins when competing for one idle slot; coarse-only stages still split
  // already-ready tasks while never arming coarse-locked stragglers.
  let mut coarse_only = test_coordinator(4, 3);
  coarse_only.active_stage = PassMask::try_new(1 << 0).unwrap();
  let c0 = Arc::new(TaskControl::new(500, 0, false));
  let c1 = Arc::new(TaskControl::new(2_000, 0, false));
  insert_active_task(&mut coarse_only, 0, Arc::clone(&c0));
  insert_active_task(&mut coarse_only, 1, Arc::clone(&c1));
  coarse_only.schedule_splits();
  assert!(!c0.has_pending_split() && !c1.has_pending_split());

  coarse_only.active_stage = PassMask::DEFAULT.first_stage();
  coarse_only.schedule_splits();
  assert!(!c0.has_pending_split() && c1.has_pending_split());

  let mut coarse_only_ready = test_coordinator(4, 2);
  coarse_only_ready.active_stage = PassMask::try_new(1 << 0).unwrap();
  let ready_coarse = Arc::new(TaskControl::new(500, 0, true));
  insert_active_task(&mut coarse_only_ready, 0, Arc::clone(&ready_coarse));
  coarse_only_ready.schedule_splits();
  assert!(ready_coarse.has_pending_split() && ready_coarse.is_interrupted());
}

#[test]
fn render_publishes_initial_splits_and_abort_restarts_on_reconnect_resize() {
  let mut coordinator = test_coordinator(4, 4);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();
  let size = Size::new(128, 128);

  let initial = coordinator.start_render(0, &mut frame_state);
  assert_eq!(initial.len(), 4);
  assert_eq!(initial.iter().map(|a| a.worker_id).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
  assert!(cursor.poll(&mut frame_state, size).is_none());
  advance_first_pass(&initial);
  let update = cursor.poll(&mut frame_state, size).expect("initial render frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.splits.len(), 4);
  assert_eq!(update.workers.iter().map(|w| w.worker_id).collect::<Vec<_>>(), vec![0, 1, 2, 3]);
  let first_image = Arc::clone(&update.image);

  exec_pause(&mut coordinator, &mut frame_state);
  assert!(cursor.poll(&mut frame_state, size).is_none());

  // While a consumer still holds `first_image`, starting a new render allocates a fresh buffer
  // (copy-on-contention) rather than racing dirty-tile bits or pixels on `first_image`.
  let restarted_tasks =
    exec_command(&mut coordinator, &mut frame_state, 7, RenderCommand::SetSize { size });
  assert_eq!(restarted_tasks.len(), 4);
  advance_first_pass(&restarted_tasks);
  let restarted = cursor.poll(&mut frame_state, size).expect("restarted frame");
  assert_eq!(restarted.render_id, 2);
  assert_eq!(restarted.acknowledged_seq, 7);
  assert!(!Arc::ptr_eq(&first_image, &restarted.image));

  // Once cancelled worker tasks and external consumer handles drop (`strong_count == 1`), starting
  // another render reuses the existing buffer.
  let second_image_ptr = Arc::as_ptr(&restarted.image);
  drop((restarted_tasks, restarted, first_image));
  let pan = ViewTransform { offset: Point::new(1.0, 0.0), ..ViewTransform::default() };
  let reused_tasks = exec_command(
    &mut coordinator,
    &mut frame_state,
    8,
    RenderCommand::TransformView { transform: pan },
  );
  assert_eq!(reused_tasks.len(), 4);
  advance_first_pass(&reused_tasks);
  let reused = cursor.poll(&mut frame_state, size).expect("reused buffer frame");
  assert_eq!(Arc::as_ptr(&reused.image), second_image_ptr);

  // Single-thread renders do not partition the viewport and must emit zero initial splits.
  let mut single_coordinator = test_coordinator(1, 1);
  let mut single_frame_state = FrameState::new();
  let mut single_cursor = FrameCursor::new();
  let single_tasks = single_coordinator.start_render(0, &mut single_frame_state);
  assert_eq!(single_tasks.len(), 1);
  advance_first_pass(&single_tasks);
  let single_update =
    single_cursor.poll(&mut single_frame_state, size).expect("single-thread initial frame");
  assert_eq!(single_update.splits, []);
}

#[test]
fn single_tile_coarse_start_arms_deferred_split_skips_clear_and_fine_start_clears_buffer() {
  let mut coord = test_coordinator(2, 2);
  coord.config.max_iterations = 8;
  let mut frame_state = FrameState::new();
  let mut tasks = exec_command(
    &mut coord,
    &mut frame_state,
    1,
    RenderCommand::SetSize { size: Size::new(64, 64) },
  );
  assert_eq!(tasks.len(), 1);
  assert_eq!(tasks[0].task.control.split_eligibility(1), None);
  assert!(tasks[0].task.control.has_pending_split() && !tasks[0].task.control.is_interrupted());
  // Running the single-tile coarse task finishes coarse passes unsplit and splits on entering 1x.
  let assignment = tasks.pop().unwrap();
  let RenderResult::Split { split } = assignment.task.run() else {
    panic!("armed coarse tile must split upon entering 1x");
  };
  assert!(split.right_work.is_some());
  drop(split);
  coord.reclaim_worker(assignment.worker_id);

  let view = coord.viewport.as_ref().unwrap().current_image().as_view();
  view.set_pixel(Point::new(0, 0), fractal_core::Rgb::WHITE, &view.dirty_batch(1));
  drop(view);
  let pan = ViewTransform { offset: Point::new(1.0, 0.0), ..ViewTransform::default() };
  let reused =
    exec_command(&mut coord, &mut frame_state, 2, RenderCommand::TransformView { transform: pan });
  assert_eq!(
    coord.viewport.as_ref().unwrap().current_image().pixels().next(),
    Some(fractal_core::Rgb::WHITE.to_u32())
  );
  drop(reused);
  let mut fine_config = coord.config.clone();
  fine_config.passes = pass_mask(1, 1);
  let fine =
    exec_command(&mut coord, &mut frame_state, 3, RenderCommand::SetConfig { config: fine_config });
  assert_eq!(fine.len(), 2);
  assert_eq!(fine[0].task.control.split_eligibility(1), Some(SplitEligibility::Ready));
  assert_eq!(coord.viewport.as_ref().unwrap().current_image().pixels().next(), Some(0));
}

#[test]
fn idle_pause_and_reachable_noop_commands_preserve_render() {
  let mut coordinator = test_coordinator(2, 2);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();
  let size = Size::new(128, 128);

  let initial =
    exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  assert_eq!(initial.len(), 2);
  assert!(matches!(
    coordinator.begin_command(2, RenderCommand::ResetView),
    BeginCommand::AcknowledgeNoOp { seq: 2 }
  ));
  assert!(matches!(
    coordinator.begin_command(3, RenderCommand::SetSize { size }),
    BeginCommand::AcknowledgeNoOp { seq: 3 }
  ));
  frame_state.acknowledge_seq(3);
  advance_first_pass(&initial);
  let update = cursor.poll(&mut frame_state, size).expect("active render frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.acknowledged_seq, 3);

  let mut stage2_assignments = Vec::new();
  for assignment in initial {
    stage2_assignments.extend(coordinator.complete_worker(
      assignment.worker_id,
      RenderResult::Complete,
      &mut frame_state,
    ));
  }
  // Tier 1 (1/4096..1x) hands off identically aligned partitions to Tier 2 (4x..64x) without
  // duplicating initial splits or emitting premature completed flashes.
  assert_eq!(stage2_assignments.len(), 2);
  let stage2_update = cursor.poll(&mut frame_state, size).expect("tier 2 transition frame");
  assert_eq!(stage2_update.splits, []);
  assert_eq!(stage2_update.completed, []);
  assert_eq!(stage2_update.completed_passes, u32::from(PassMask::DEFAULT.first_stage().bits()));
  for assignment in stage2_assignments {
    let follow_up =
      coordinator.complete_worker(assignment.worker_id, RenderResult::Complete, &mut frame_state);
    assert!(follow_up.is_empty());
  }
  assert!(coordinator.is_all_workers_available());
  let completed = cursor.poll(&mut frame_state, size).expect("completed render frame");
  assert_eq!(completed.render_id, 1);

  assert!(coordinator.begin_pause().is_none());
  assert!(matches!(
    coordinator.begin_command(4, RenderCommand::SetSize { size }),
    BeginCommand::AcknowledgeNoOp { seq: 4 }
  ));

  frame_state.begin_session();
  let mut fresh_cursor = FrameCursor::new();
  let refreshed = fresh_cursor.poll(&mut frame_state, size).expect("session refresh frame");
  assert_eq!(refreshed.render_id, 1);
  assert_eq!(refreshed.acknowledged_seq, 0);

  for _ in 0..80 {
    coordinator.apply_non_size_command(RenderCommand::TransformView {
      transform: ViewTransform {
        anchor: Point::new(4.0, 4.0),
        log_scale: 0.5,
        ..ViewTransform::default()
      },
    });
  }
  assert!(!coordinator.apply_non_size_command(RenderCommand::TransformView {
    transform: ViewTransform {
      anchor: Point::new(4.0, 4.0),
      log_scale: 0.5,
      ..ViewTransform::default()
    },
  }));
  assert!(!coordinator.apply_non_size_command(RenderCommand::TransformView {
    transform: ViewTransform { offset: Point::new(1.0e16, 0.0), ..ViewTransform::default() },
  }));
}

#[test]
fn set_view_publishes_rotated_pose_acknowledges_noop_and_syncs_pending_size() {
  let mut coordinator = test_coordinator(2, 2);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();
  let initial_size = Size::new(128, 128);
  let resized = Size::new(192, 128);
  let target_center = Point::new(-0.75, 0.1);
  let target_span = 1.5;
  let target_rotation = 0.65;

  let initial = exec_command(
    &mut coordinator,
    &mut frame_state,
    1,
    RenderCommand::SetSize { size: initial_size },
  );
  for assignment in initial {
    coordinator.reclaim_worker(assignment.worker_id);
  }

  let view_command =
    RenderCommand::SetView { view: ViewportView::new(target_center, target_span, target_rotation) };
  let rotated = exec_command(&mut coordinator, &mut frame_state, 2, view_command.clone());
  assert_eq!(rotated.len(), 2);
  assert!(matches!(
    coordinator.begin_command(3, view_command),
    BeginCommand::AcknowledgeNoOp { seq: 3 }
  ));
  advance_first_pass(&rotated);
  let update = cursor.poll(&mut frame_state, initial_size).expect("rotated set_view frame");
  assert!((update.viewport_pose.center.x - target_center.x).abs() < 1e-12);
  assert!((update.viewport_pose.center.y - target_center.y).abs() < 1e-12);
  assert!((update.viewport_pose.rotation - target_rotation).abs() < 1e-12);

  // Queued SetView after a pending SetSize in the same drain batch must sync pending_space_size
  // before setting the view so span computes against `resized`, not `initial_size`.
  let BeginCommand::Drain { mut batch } =
    coordinator.begin_command(4, RenderCommand::SetSize { size: resized })
  else {
    panic!("changed size must drain");
  };
  let queued_view = ViewportView::new(Point::new(0.25, -0.25), 2.0, -0.4);
  coordinator.apply_queued_command(&mut batch, 5, RenderCommand::SetView { view: queued_view });
  drain_active_workers(&mut coordinator);
  let assignments = coordinator.finish_batch(batch, &mut frame_state);
  assert_eq!(assignments.len(), 2);

  let expected_space = CartesianSpace::from_view(resized, queued_view);
  assert_eq!(coordinator.viewport.as_ref().unwrap().cartesian_space(), expected_space);
}

#[test]
fn reset_view_and_cold_boot_use_per_fractal_default_views() {
  let size = Size::new(20, 12);
  let mut julia_config = RenderConfig::new(non_zero(2));
  julia_config.fractal = Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } };
  let mut coordinator = RenderCoordinator::new(julia_config.clone());
  let mut frame_state = FrameState::new();

  let tasks = exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  assert!(!tasks.is_empty());
  assert_eq!(
    coordinator.viewport.as_ref().unwrap().cartesian_space(),
    default_space(size, julia_config.fractal),
  );
  assert!(matches!(
    coordinator.begin_command(2, RenderCommand::ResetView),
    BeginCommand::AcknowledgeNoOp { seq: 2 }
  ));

  let mut mandelbrot_config = julia_config;
  mandelbrot_config.fractal = Fractal::Mandelbrot;
  drop(exec_command(
    &mut coordinator,
    &mut frame_state,
    3,
    RenderCommand::SetConfig { config: mandelbrot_config },
  ));
  let reset_tasks = exec_command(&mut coordinator, &mut frame_state, 4, RenderCommand::ResetView);
  assert!(!reset_tasks.is_empty());
  assert_eq!(
    coordinator.viewport.as_ref().unwrap().cartesian_space(),
    default_space(size, Fractal::Mandelbrot),
  );
}

#[test]
fn cold_connect_and_paused_resize_batches_skip_eager_image_allocations() {
  let mut base_config = RenderConfig::new(non_zero(2));
  let mut coordinator = RenderCoordinator::new(base_config.clone());
  let mut frame_state = FrameState::new();
  let pre_pan_size = Size::new(20, 12);
  let final_size = Size::new(24, 18);

  // Paused resize batch updates coordinate space without allocating a SafeImage, and subsequent
  // non-size commands allocate at the new size.
  let BeginCommand::Drain { mut batch } =
    coordinator.begin_command(1, RenderCommand::SetSize { size: Size::new(16, 16) })
  else {
    panic!("cold resize must drain");
  };
  batch.pause();
  assert!(coordinator.finish_batch(batch, &mut frame_state).is_empty());
  assert_eq!(coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size), None);

  let reset_after_pause =
    exec_command(&mut coordinator, &mut frame_state, 2, RenderCommand::ResetView);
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
  let BeginCommand::Drain { batch: mut paused_resize } =
    coordinator.begin_command(3, RenderCommand::SetSize { size: pre_pan_size })
  else {
    panic!("changed size must drain");
  };
  paused_resize.pause();
  assert!(coordinator.finish_batch(paused_resize, &mut frame_state).is_empty());
  assert_eq!(coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size), None);
  coordinator.viewport =
    Some(ViewportState::new_space_only(Size::new(16, 16), Fractal::Mandelbrot.default_view()));

  base_config.max_iterations = 250;
  let BeginCommand::Drain { mut batch } =
    coordinator.begin_command(10, RenderCommand::SetSize { size: Size::new(500, 500) })
  else {
    panic!("initial resize must drain");
  };
  coordinator.apply_queued_command(
    &mut batch,
    11,
    RenderCommand::SetSize { size: Size::new(1_000, 10) },
  );
  coordinator.apply_queued_command(
    &mut batch,
    12,
    RenderCommand::SetConfig { config: base_config.clone() },
  );
  coordinator.apply_queued_command(&mut batch, 13, RenderCommand::SetSize { size: pre_pan_size });
  let pan = ViewTransform { offset: Point::new(4.0, -2.0), ..ViewTransform::default() };
  coordinator.apply_queued_command(&mut batch, 14, RenderCommand::TransformView { transform: pan });
  assert_eq!(coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size), None);
  coordinator.apply_queued_command(
    &mut batch,
    15,
    RenderCommand::SetSize { size: Size::new(10, 1_000) },
  );
  coordinator.apply_queued_command(&mut batch, 16, RenderCommand::SetSize { size: final_size });

  let assignments = coordinator.finish_batch(batch, &mut frame_state);
  assert_eq!(assignments.len(), 1);
  assert_eq!(coordinator.config.max_iterations, 250);
  assert!(matches!(
    coordinator.begin_command(17, RenderCommand::SetConfig { config: base_config }),
    BeginCommand::AcknowledgeNoOp { seq: 17 }
  ));

  let viewport = coordinator.viewport.as_ref().unwrap();
  assert_eq!(viewport.allocated_image_size(), Some(final_size));

  let mut expected_space = default_space(Size::new(16, 16), Fractal::Mandelbrot);
  expected_space.set_image_size(pre_pan_size);
  expected_space.transform_view(pan);
  expected_space.set_image_size(final_size);
  assert_eq!(viewport.cartesian_space(), expected_space);

  advance_first_pass(&assignments);
  let update = FrameCursor::new().poll(&mut frame_state, final_size).expect("final batch frame");
  assert_eq!(update.render_id, 2);
  assert_eq!(update.acknowledged_seq, 16);
  assert_eq!(update.viewport_pose, expected_space.pose());
}

#[test]
fn cropped_split_completion_and_cooperative_yield_refresh_controls_and_splits() {
  let mut coordinator = test_coordinator(4, 4);
  coordinator.config.max_iterations = 16;
  let pass_1x = pass_mask(1, 1);
  let pass_4x = pass_mask(1, 2);
  coordinator.config.passes = union_masks(pass_1x, pass_4x);
  coordinator.active_stage = coordinator.config.passes.first_stage();
  let size = Size::new(10, 10);
  let mut viewport = ViewportState::new_space_only(size, Fractal::Mandelbrot.default_view());
  let image = viewport.acquire_writable_image(true);
  coordinator.viewport = Some(viewport);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  let worker_id = 0;
  let initial_task_id = coordinator.allocate_task_id();
  let control = Arc::new(TaskControl::new(100, u8::try_from(pass_1x.first_pass()).unwrap(), true));
  coordinator.active_count = 1;
  coordinator.active_tasks[worker_id] = Some(ActiveTask {
    control: Arc::clone(&control),
    bounds: Rect::new(Point::new(0, 0), size),
    task_id: initial_task_id,
  });
  frame_state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 1,
      passes: coordinator.config.passes,
      stage_passes: coordinator.active_stage,
      viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 0.4, 0.0),
    },
    coordinator.active_worker_entries(),
    Vec::new(),
  );

  let cropped = image.as_view().crop(Rect::new(Point::new(2, 4), Size::new(8, 6)));
  let (left_view, right_view) = cropped.split_vertically(1);
  let split = SplitWork {
    left_work: RenderWork::new(left_view, coordinator.config.strategy, coordinator.active_stage),
    right_work: Some(RenderWork::new(
      right_view,
      coordinator.config.strategy,
      coordinator.active_stage,
    )),
  };
  let mut queue: VecDeque<WorkerAssignment> = coordinator
    .complete_worker(worker_id, RenderResult::Split { split: Box::new(split) }, &mut frame_state)
    .into();

  let mut completed = Vec::new();
  // Flush 1 pixel so the active 1x frame is not suppressed by the empty-initial-frame guard.
  let view = image.as_view();
  view.set_pixel(Point::new(0, 0), fractal_core::Rgb::WHITE, &view.dirty_batch(1));
  let update = cursor.poll(&mut frame_state, size).expect("split frame");
  assert_eq!(update.splits.len(), 2);
  assert_eq!(update.completed, []);
  assert_eq!(update.workers.len(), 2);
  // Original worker keeps its task_id across split; stolen half receives a distinct task_id.
  assert_eq!(update.workers[0].worker_id, 0);
  assert_eq!(update.workers[0].task_id, initial_task_id);
  assert_eq!(update.workers[1].worker_id, 1);
  assert_ne!(update.workers[1].task_id, initial_task_id);

  let first_assignment = queue.pop_front().unwrap();
  let yielded = first_assignment.task.work;
  let resumed = coordinator.complete_worker(
    first_assignment.worker_id,
    RenderResult::Yield { work: Box::new(yielded) },
    &mut frame_state,
  );
  assert_eq!(resumed.len(), 1);
  // `complete_worker(Yield)` must re-arm `schedule_splits()` when idle threads exist, keep the
  // worker's task_id intact for continuous cursor trails, and refresh `FrameState`.
  assert!(resumed[0].task.control.has_pending_split());
  resumed[0].task.control.set_current_pixel(Point::new(3, 5));
  let update = cursor.poll(&mut frame_state, size).expect("resumed cursor frame");
  assert!(update.workers.iter().any(|w| w.worker_id == 0
    && w.task_id == initial_task_id
    && w.cursor == Some(Point::new(3, 5))));
  queue.extend(resumed);

  while let Some(assignment) = queue.pop_front() {
    let result = assignment.task.run();
    queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
    if let Some(update) = cursor.poll(&mut frame_state, size) {
      completed.extend_from_slice(&update.completed);
    }
  }
  assert!(coordinator.is_all_workers_available());
  assert_exact_overlay_coverage(size, &completed);
}

fn assert_exact_overlay_coverage(size: Size<u32>, completed: &[OverlayRect]) {
  let mut coverage = vec![0_u8; usize::try_from(size.area()).unwrap()];
  for overlay_rect in completed {
    let rect = overlay_rect.bounds;
    for y in rect.origin.y..(rect.origin.y + rect.size.height) {
      for x in rect.origin.x..(rect.origin.x + rect.size.width) {
        coverage[(y * size.width + x) as usize] += 1;
      }
    }
  }
  assert!(coverage.into_iter().all(|count| count == 1));
}
