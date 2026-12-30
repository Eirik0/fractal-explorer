use std::collections::VecDeque;
use std::num::NonZeroU32;

use fractal_core::{Point, SafeImage, ViewportPose};
use proptest::prelude::*;

use super::*;
use crate::fractals::{Fractal, Julia};
use crate::render::task::SplitWork;
use crate::render::{FrameCursor, FrameUpdate, PassMask, RenderStrategy};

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
  drop(viewport.acquire_writable_image());
  coordinator.viewport = Some(viewport);
  coordinator
}

fn insert_active_task(
  coordinator: &mut RenderCoordinator,
  worker_id: usize,
  control: Arc<TaskControl>,
) {
  let task_id = coordinator.allocate_task_id();
  assert!(coordinator.active_tasks[worker_id].is_none());
  coordinator.active_count += 1;
  coordinator.active_tasks[worker_id] =
    Some(ActiveTask { control, bounds: Rect::new(Point::new(0, 0), Size::new(16, 16)), task_id });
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

fn apply_trace_command(
  coordinator: &mut RenderCoordinator,
  frame_state: &mut FrameState,
  queue: &mut VecDeque<WorkerAssignment>,
  seq: u32,
  command: RenderCommand,
) {
  match coordinator.begin_command(seq, command) {
    BeginCommand::Drain { batch } => {
      queue.clear();
      drain_active_workers(coordinator);
      queue.extend(coordinator.finish_batch(batch, frame_state));
    }
    BeginCommand::AcknowledgeNoOp { seq } => frame_state.acknowledge_seq(seq),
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

fn apply_frame_update_tiles(
  canvas: &mut Vec<u32>,
  canvas_size: &mut Option<Size<u32>>,
  update: &FrameUpdate,
) {
  let image_size = update.image.size();
  if *canvas_size != Some(image_size) {
    *canvas_size = Some(image_size);
    canvas.clear();
    canvas.resize(usize::try_from(image_size.area()).unwrap(), 0);
  }
  let stride = image_size.width as usize;
  let mut tile_words = Vec::new();
  for &rect in &update.tiles {
    let w = rect.size.width as usize;
    let h = rect.size.height as usize;
    tile_words.resize(w * h, [0_u8; 4]);
    update.image.copy_rect_le_bytes(rect, &mut tile_words);
    for (row, source_row) in tile_words.chunks_exact(w).enumerate() {
      let destination_offset = (rect.origin.y as usize + row) * stride + rect.origin.x as usize;
      for (destination, &bytes) in
        canvas[destination_offset..destination_offset + w].iter_mut().zip(source_row)
      {
        *destination = u32::from_le_bytes(bytes);
      }
    }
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
  assert!(control_0.is_splitting());
  assert!(control_1.is_splitting());

  let control_2 = Arc::new(TaskControl::new(9_000, 0, true));
  insert_active_task(&mut coordinator, 2, Arc::clone(&control_2));
  coordinator.schedule_splits();
  assert!(!control_2.is_splitting());
}

#[test]
fn schedule_splits_ignores_single_pixel_and_final_pixel_tasks() {
  let mut coordinator = test_coordinator(4, 4);

  let single_pixel = Arc::new(TaskControl::new(10_000, 0, false));
  let final_pixel = Arc::new(TaskControl::new(
    PASSES[coordinator.active_stage.last_pass()].samples_per_pixel(),
    0,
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
  drop(restarted_tasks);
  drop(restarted);
  drop(first_image);
  let reused_tasks = exec_command(
    &mut coordinator,
    &mut frame_state,
    8,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(1.0, 0.0), ..ViewTransform::default() },
    },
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
  assert_eq!(stage2_update.completed_passes, (1 << 6) - 1);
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
  coordinator.config.passes = PassMask::try_new((1 << 5) | (1 << 6)).unwrap();
  coordinator.active_stage = coordinator.config.passes.first_stage();
  let size = Size::new(10, 10);
  let mut viewport = ViewportState::new_space_only(size, Fractal::Mandelbrot.default_view());
  let image = viewport.acquire_writable_image();
  coordinator.viewport = Some(viewport);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  let worker_id = 0;
  let initial_task_id = coordinator.allocate_task_id();
  let control = Arc::new(TaskControl::new(100, 5, true));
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
  let (left_view, right_view) = cropped.split_vertically();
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
  view.set_pixel(Point::new(0, 0), fractal_core::Rgb::WHITE, &view.dirty_batch());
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
  assert!(resumed[0].task.control.is_splitting());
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

#[derive(Clone, Copy, Debug)]
enum CoordTraceOp {
  Pan { dx: f64, dy: f64 },
  Pause,
  ResetView,
  Rotate { delta_rotation: f64 },
  SetSize { width: u32, height: u32 },
  SetView { center_x: f64, center_y: f64, span: f64, rotation: f64 },
  StepWorker { force_yield: bool },
  Zoom { factor: f64 },
}

fn coord_trace_op_strategy() -> impl Strategy<Value = CoordTraceOp> {
  prop_oneof![
    (4_u32..=12, 4_u32..=12).prop_map(|(width, height)| CoordTraceOp::SetSize { width, height }),
    (-10.0_f64..=10.0, -10.0_f64..=10.0).prop_map(|(dx, dy)| CoordTraceOp::Pan { dx, dy }),
    (-0.5_f64..=0.5).prop_map(|factor| CoordTraceOp::Zoom { factor }),
    (-1.5_f64..=1.5).prop_map(|delta_rotation| CoordTraceOp::Rotate { delta_rotation }),
    (-1.0_f64..=1.0, -1.0_f64..=1.0, 0.5_f64..=4.0, -std::f64::consts::PI..=std::f64::consts::PI,)
      .prop_map(|(center_x, center_y, span, rotation)| CoordTraceOp::SetView {
        center_x,
        center_y,
        span,
        rotation,
      }),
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
    two_tier in any::<bool>(),
    ops in proptest::collection::vec(coord_trace_op_strategy(), 1..=16),
  ) {
    let mut base_config = RenderConfig::new(non_zero(max_threads));
    base_config.max_iterations = 8;
    base_config.strategy = RenderStrategy::Scanline;
    base_config.passes =
      PassMask::try_new(if two_tier { (1 << 4) | (1 << 5) | (1 << 6) } else { 1 << 5 }).unwrap();

    let mut coordinator = RenderCoordinator::new(base_config);
    let mut frame_state = FrameState::new();
    let mut cursor = FrameCursor::new();
    let mut queue: VecDeque<WorkerAssignment> = VecDeque::new();
    let mut last_render_id = 0_u32;
    let mut next_seq = 0_u32;
    let mut client_canvas: Vec<u32> = Vec::new();
    let mut client_canvas_size: Option<Size<u32>> = None;

    for op in ops {
      let command = match op {
        CoordTraceOp::SetSize { width, height } => {
          Some(RenderCommand::SetSize { size: Size::new(width, height) })
        }
        CoordTraceOp::Pan { dx, dy } => Some(RenderCommand::TransformView {
          transform: ViewTransform { offset: Point::new(dx, dy), ..ViewTransform::default() },
        }),
        CoordTraceOp::Zoom { factor } => Some(RenderCommand::TransformView {
          transform: ViewTransform {
            anchor: Point::new(2.0, 2.0),
            log_scale: factor,
            ..ViewTransform::default()
          },
        }),
        CoordTraceOp::Rotate { delta_rotation } => Some(RenderCommand::TransformView {
          transform: ViewTransform {
            anchor: Point::new(2.0, 2.0),
            delta_rotation,
            ..ViewTransform::default()
          },
        }),
        CoordTraceOp::SetView { center_x, center_y, span, rotation } => {
          Some(RenderCommand::SetView {
            view: ViewportView::new(Point::new(center_x, center_y), span, rotation),
          })
        }
        CoordTraceOp::ResetView => Some(RenderCommand::ResetView),
        CoordTraceOp::Pause => {
          if let Some(batch) = coordinator.begin_pause() {
            queue.clear();
            drain_active_workers(&mut coordinator);
            let assignments = coordinator.finish_batch(batch, &mut frame_state);
            prop_assert!(assignments.is_empty());
            prop_assert!(coordinator.is_all_workers_available());
          }
          None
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
          None
        }
      };
      if let Some(command) = command {
        next_seq += 1;
        apply_trace_command(&mut coordinator, &mut frame_state, &mut queue, next_seq, command);
      }

      let active_count = coordinator.active_tasks.iter().filter(|slot| slot.is_some()).count();
      prop_assert_eq!(coordinator.active_count, active_count);
      let max_allowed = usize::try_from(coordinator.config.thread_count().get()).unwrap();
      for (id, slot) in coordinator.active_tasks.iter().enumerate() {
        if slot.is_some() {
          prop_assert!(id < max_allowed);
        }
      }
      if let Some(size) = coordinator.viewport.as_ref().and_then(ViewportState::allocated_image_size)
        && let Some(update) = cursor.poll(&mut frame_state, size)
      {
        prop_assert!(update.render_id >= last_render_id);
        last_render_id = update.render_id;
        apply_frame_update_tiles(&mut client_canvas, &mut client_canvas_size, &update);
      }
    }

    // Drive any remaining queued tasks to completion and confirm incremental dirty-tile parity
    // against a fresh Scanline reference render of the final viewport state.
    while let Some(assignment) = queue.pop_front() {
      let result = assignment.task.run();
      queue.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
    }
    prop_assert!(coordinator.is_all_workers_available());

    if coordinator.has_valid_render
      && let Some(viewport) = coordinator.viewport.as_ref()
      && let Some(size) = viewport.allocated_image_size()
    {
      if let Some(update) = cursor.poll(&mut frame_state, size) {
        apply_frame_update_tiles(&mut client_canvas, &mut client_canvas_size, &update);
      }
      let ref_image = Arc::new(SafeImage::new(size));
      let ref_work = RenderWork::new(
        ref_image.as_view(),
        RenderStrategy::Scanline,
        coordinator.config.passes,
      );
      let ref_control = Arc::new(TaskControl::new(
        ref_work.count_remaining_samples(coordinator.config.passes),
        ref_work.current_pass(),
        false,
      ));
      let mut ref_config = coordinator.config.clone();
      ref_config.strategy = RenderStrategy::Scanline;
      let ref_result = RenderTask {
        config: ref_config,
        work: ref_work,
        cartesian_space: viewport.cartesian_space(),
        control: ref_control,
      }
      .run();
      prop_assert!(matches!(ref_result, RenderResult::Complete));
      prop_assert_eq!(client_canvas, ref_image.pixels().collect::<Vec<_>>());
    }
  }
}
