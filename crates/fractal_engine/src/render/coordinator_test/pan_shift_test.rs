use std::collections::VecDeque;
use std::num::NonZeroU32;

use fractal_core::{Interrupt, Point, Size, ViewTransform};

use super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;
use crate::render::{FrameCursor, RenderStrategy};

fn non_zero(value: u32) -> NonZeroU32 {
  NonZeroU32::new(value).unwrap()
}

fn exec_command(
  coordinator: &mut RenderCoordinator,
  frame_state: &mut FrameState,
  seq: u32,
  command: RenderCommand,
) -> Vec<WorkerAssignment> {
  match coordinator.begin_command(seq, command) {
    BeginCommand::Drain { batch } => {
      let active_ids: Vec<usize> = coordinator
        .scheduler
        .active_worker_entries()
        .map(|entry| usize::try_from(entry.worker_id).unwrap())
        .collect();
      for worker_id in active_ids {
        coordinator.reclaim_worker(worker_id);
      }
      coordinator.finish_batch(batch, frame_state)
    }
    BeginCommand::AcknowledgeNoOp { seq: ack_seq } => {
      frame_state.acknowledge_seq(ack_seq);
      Vec::new()
    }
  }
}

fn run_to_completion(
  coordinator: &mut RenderCoordinator,
  frame_state: &mut FrameState,
  initial: Vec<WorkerAssignment>,
) {
  let mut queue: VecDeque<WorkerAssignment> = initial.into();
  while let Some(assignment) = queue.pop_front() {
    let result = assignment.task.run();
    queue.extend(coordinator.complete_worker(assignment.worker_id, result, frame_state));
  }
}

#[test]
fn integer_pan_preserves_settled_pixels_renders_only_exposed_strip_and_coalesces_zero_net_pan() {
  let size = Size::new(128, 96);
  let mut config = RenderConfig::new(non_zero(2));
  config.max_iterations = 16;
  config.strategy = RenderStrategy::Scanline;
  config.passes = union_masks(pass_mask(64, 1), union_masks(pass_mask(1, 1), pass_mask(1, 2)));

  let mut coordinator = RenderCoordinator::new(config);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  let initial =
    exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  run_to_completion(&mut coordinator, &mut frame_state, initial);
  let settled = cursor.poll(&mut frame_state, size).expect("settled initial frame");
  let epoch = settled.surface_epoch;
  assert_eq!((settled.pan_x, settled.pan_y), (0, 0));
  drop(settled);

  // Pan right +20 px: surface_epoch stays identical, pan_x advances to +20, and ONLY x in [0, 20)
  // is assigned to workers (settled 4x interior x in [20, 128) is never re-rendered).
  let pan_tasks = exec_command(
    &mut coordinator,
    &mut frame_state,
    2,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(20.0, 0.0), ..ViewTransform::default() },
    },
  );
  assert!(!pan_tasks.is_empty());
  for assignment in &pan_tasks {
    let bounds = assignment.task.work.image().bounds();
    assert!(bounds.origin.x + bounds.size.width <= 20, "pan must not re-render preserved overlap");
  }
  run_to_completion(&mut coordinator, &mut frame_state, pan_tasks);
  let panned = cursor.poll(&mut frame_state, size).expect("settled panned frame");
  assert_eq!(panned.surface_epoch, epoch);
  assert_eq!((panned.pan_x, panned.pan_y), (20, 0));
  drop(panned);

  // Coalesced +10 followed by -10 inside one PendingBatch cancels to zero net pan and finishes
  // immediately without launching redundant workers or bumping surface_epoch.
  let BeginCommand::Drain { mut batch } = coordinator.begin_command(
    3,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(10.0, 0.0), ..ViewTransform::default() },
    },
  ) else {
    panic!("+10 pan must drain");
  };
  coordinator.apply_queued_command(
    &mut batch,
    4,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(-10.0, 0.0), ..ViewTransform::default() },
    },
  );
  let noop_tasks = coordinator.finish_batch(batch, &mut frame_state);
  assert!(noop_tasks.is_empty());
  let ack = cursor.poll(&mut frame_state, size).expect("zero-net-pan ack");
  assert_eq!(ack.acknowledged_seq, 4);
  assert_eq!(ack.surface_epoch, epoch);
  assert_eq!((ack.pan_x, ack.pan_y), (20, 0));
}

#[test]
fn pan_during_active_aa_drops_cancelled_dirty_tiles_and_clamps_unpublished_passes() {
  let size = Size::new(192, 64);
  let mut config = RenderConfig::new(non_zero(2));
  config.max_iterations = 16;
  config.strategy = RenderStrategy::Scanline;
  config.passes = union_masks(pass_mask(64, 1), union_masks(pass_mask(1, 1), pass_mask(1, 2)));

  let mut coordinator = RenderCoordinator::new(config);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  // Complete Stage 1 (1/4096 + 1x) and publish it, letting Stage 2 (4x) launch across all 3 tiles.
  let initial =
    exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  let mut stage2 = Vec::new();
  for assignment in initial {
    let result = assignment.task.run();
    stage2.extend(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
  }
  assert!(!stage2.is_empty());
  let stage1_published = cursor.poll(&mut frame_state, size).expect("stage 1 published");
  let epoch = stage1_published.surface_epoch;
  drop(stage1_published);

  // Dirty all 3 tile columns via Stage 2 (4x) without polling, simulating in-flight 4x work right
  // before a pan arrives.
  let image = coordinator.viewport.as_ref().unwrap().current_image();
  {
    let view = image.as_view();
    let batch = view.dirty_batch(1);
    view.set_pixel(Point::new(10, 10), fractal_core::Rgb::WHITE, &batch);
    view.set_pixel(Point::new(90, 10), fractal_core::Rgb::WHITE, &batch);
    view.set_pixel(Point::new(150, 10), fractal_core::Rgb::WHITE, &batch);
  }
  drop(image);
  drop(stage2);

  // Pan +20 px right: Stage 1 must render only [0, 20) and transmit only column 0 [0, 64), NOT
  // the cancelled 4x tiles in [64, 192).
  let pan_tasks = exec_command(
    &mut coordinator,
    &mut frame_state,
    2,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(20.0, 0.0), ..ViewTransform::default() },
    },
  );
  assert_eq!(coordinator.surface_epoch, epoch);
  for assignment in pan_tasks {
    let bounds = assignment.task.work.image().bounds();
    assert!(bounds.origin.x + bounds.size.width <= 20);
    let result = assignment.task.run();
    drop(coordinator.complete_worker(assignment.worker_id, result, &mut frame_state));
  }
  let pan_stage1 = cursor.poll(&mut frame_state, size).expect("pan stage 1 frame");
  assert_eq!(pan_stage1.surface_epoch, epoch);
  assert_eq!(pan_stage1.pan_x, 20);
  assert_eq!(pan_stage1.tiles.len(), 1);
  assert_eq!(pan_stage1.tiles[0].rect, Rect::new(Point::new(0, 0), Size::new(64, 64)));
  drop(pan_stage1);
}

#[test]
fn reconnect_forces_fresh_epoch_then_reuses_and_offscreen_vertical_pan_resets() {
  let size = Size::new(128, 64);
  let mut config = RenderConfig::new(non_zero(2));
  config.max_iterations = 16;
  config.strategy = RenderStrategy::Scanline;
  config.passes = union_masks(pass_mask(64, 1), pass_mask(1, 1));

  let mut coordinator = RenderCoordinator::new(config);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  let initial =
    exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  run_to_completion(&mut coordinator, &mut frame_state, initial);
  let settled = cursor.poll(&mut frame_state, size).expect("initial settled frame");
  let epoch = settled.surface_epoch;
  drop(settled);

  // Execute one settled pan first so `valid_rects_baseline` is non-empty, ensuring `begin_session`
  // blocks pan-shift reuse solely via `needs_full_sync` rather than empty-baseline clamping.
  let warm_pan = exec_command(
    &mut coordinator,
    &mut frame_state,
    2,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(8.0, 0.0), ..ViewTransform::default() },
    },
  );
  run_to_completion(&mut coordinator, &mut frame_state, warm_pan);
  let warmed = cursor.poll(&mut frame_state, size).expect("warmed pan frame");
  assert_eq!(warmed.surface_epoch, epoch);
  drop(warmed);

  // If a reconnect session requires a full sync, a pan before refresh starts a fresh surface_epoch,
  // and once that fresh epoch starts `needs_full_sync` clears so a subsequent pan reuses it.
  frame_state.begin_session();
  let post_reconnect_pan = exec_command(
    &mut coordinator,
    &mut frame_state,
    3,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(10.0, 0.0), ..ViewTransform::default() },
    },
  );
  assert!(!post_reconnect_pan.is_empty());
  let post_reconnect_epoch = coordinator.surface_epoch;
  assert_ne!(post_reconnect_epoch, epoch);
  run_to_completion(&mut coordinator, &mut frame_state, post_reconnect_pan);
  drop(cursor.poll(&mut frame_state, size).expect("post-reconnect settled frame"));

  let second_pan = exec_command(
    &mut coordinator,
    &mut frame_state,
    4,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(10.0, 0.0), ..ViewTransform::default() },
    },
  );
  assert!(!second_pan.is_empty());
  assert_eq!(coordinator.surface_epoch, post_reconnect_epoch);
  run_to_completion(&mut coordinator, &mut frame_state, second_pan);

  // Off-screen vertical pan (`|dy| >= height`, `dx == 0`) falls back to a fresh surface_epoch.
  let offscreen_vertical = exec_command(
    &mut coordinator,
    &mut frame_state,
    5,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(0.0, 64.0), ..ViewTransform::default() },
    },
  );
  assert!(!offscreen_vertical.is_empty());
  assert_ne!(coordinator.surface_epoch, post_reconnect_epoch);
}

#[test]
fn cancelled_base_stage_promotes_completed_pass_only_when_pending_regions_are_empty() {
  let size = Size::new(128, 64);
  let mut config = RenderConfig::new(non_zero(1));
  config.max_iterations = 16;
  config.strategy = RenderStrategy::Scanline;
  config.passes = union_masks(pass_mask(64, 1), pass_mask(1, 1));

  let mut coordinator = RenderCoordinator::new(config);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  // Case 1: Empty `pending_regions`, worker advances past pass 0 (`1/4096`), pass 0 is published,
  // then render is cancelled by a pan: `promote_cancelled_stage_progress` promotes pass 0 so the
  // pan preserves pass 0 on the overlap region without resetting `surface_epoch`.
  let initial =
    exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  assert_eq!(initial.len(), 1);
  let epoch = coordinator.surface_epoch;
  let image = coordinator.viewport.as_ref().unwrap().current_image();
  let view = image.as_view();
  view.fill_rect(
    Rect::new(Point::new(0, 0), size),
    fractal_core::Rgb::WHITE,
    &view.dirty_batch(64),
  );
  drop(image);
  initial[0].task.control.set_current_pass(6);
  let published_pass0 = cursor.poll(&mut frame_state, size).expect("published pass 0");
  assert_eq!(published_pass0.completed_passes, 1);
  drop(published_pass0);

  let BeginCommand::Drain { batch } = coordinator.begin_command(
    2,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(16.0, 0.0), ..ViewTransform::default() },
    },
  ) else {
    panic!("expected drain");
  };
  coordinator.reclaim_worker(initial[0].worker_id);
  let pan_tasks = coordinator.finish_batch(batch, &mut frame_state);
  assert!(!pan_tasks.is_empty());
  assert_eq!(coordinator.surface_epoch, epoch);
  assert_eq!(
    coordinator.valid_rects.rect_for(0),
    Some(Rect::new(Point::new(16, 0), Size::new(112, 64)))
  );
  assert_eq!(coordinator.valid_rects.rect_for(6), None);
  run_to_completion(&mut coordinator, &mut frame_state, pan_tasks);
  drop(cursor.poll(&mut frame_state, size));

  // Case 2: Non-empty `pending_regions` (1-thread diagonal pan leaves a queued exposed strip):
  // cancelling the first worker after it advances past pass 0 must NOT falsely promote pass 0
  // across the queued strip on a subsequent pan.
  let diagonal_tasks = exec_command(
    &mut coordinator,
    &mut frame_state,
    3,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(16.0, 16.0), ..ViewTransform::default() },
    },
  );
  assert_eq!(diagonal_tasks.len(), 1);
  assert_ne!(coordinator.scheduler.pending_regions().len(), 0);
  diagonal_tasks[0].task.control.set_current_pass(6);
  let BeginCommand::Drain { batch: batch2 } = coordinator.begin_command(
    4,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(8.0, 0.0), ..ViewTransform::default() },
    },
  ) else {
    panic!("expected drain on active diagonal pan");
  };
  assert_eq!(diagonal_tasks[0].task.control.check_interrupt(), Err(Interrupt::Cancel));
  coordinator.reclaim_worker(diagonal_tasks[0].worker_id);
  drop(coordinator.finish_batch(batch2, &mut frame_state));
  assert_eq!(
    coordinator.valid_rects.rect_for(0),
    Some(Rect::new(Point::new(24, 16), Size::new(104, 48)))
  );
}

#[test]
fn queued_diagonal_pan_regions_dispatch_on_completion_and_clear_on_pause() {
  let size = Size::new(128, 64);
  let mut config = RenderConfig::new(non_zero(1));
  config.max_iterations = 16;
  config.strategy = RenderStrategy::Scanline;
  config.passes = union_masks(pass_mask(64, 1), pass_mask(1, 1));

  let mut coordinator = RenderCoordinator::new(config);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  let initial =
    exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  run_to_completion(&mut coordinator, &mut frame_state, initial);
  drop(cursor.poll(&mut frame_state, size));

  // Diagonal pan on 1 thread produces multiple exposed strips; completing the first must dispatch
  // the next queued strip instead of dropping it.
  let diagonal_tasks = exec_command(
    &mut coordinator,
    &mut frame_state,
    2,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(16.0, 16.0), ..ViewTransform::default() },
    },
  );
  assert_eq!(diagonal_tasks.len(), 1);
  let queued_count = coordinator.scheduler.pending_regions().len();
  assert_ne!(queued_count, 0);
  let next_tasks = coordinator.complete_worker(
    diagonal_tasks[0].worker_id,
    RenderResult::Complete,
    &mut frame_state,
  );
  assert_eq!(next_tasks.len(), 1);
  assert_eq!(coordinator.scheduler.pending_regions().len(), queued_count - 1);

  // Starting another diagonal pan leaving queued regions and pausing must cancel the active worker
  // and clear the pending-region queue on batch finish.
  let pause_tasks = exec_command(
    &mut coordinator,
    &mut frame_state,
    3,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(8.0, 8.0), ..ViewTransform::default() },
    },
  );
  assert_ne!(coordinator.scheduler.pending_regions().len(), 0);
  let pause_batch = coordinator.begin_pause().expect("active worker can pause");
  assert_eq!(pause_tasks[0].task.control.check_interrupt(), Err(Interrupt::Cancel));
  coordinator.reclaim_worker(pause_tasks[0].worker_id);
  assert!(coordinator.finish_batch(pause_batch, &mut frame_state).is_empty());
  assert_eq!(coordinator.scheduler.pending_regions(), []);
}

#[test]
fn consecutive_pan_publishes_pass0_immediately_when_stage_a_hands_off_to_coarse_stage_b() {
  let size = Size::new(128, 64);
  let mut config = RenderConfig::new(non_zero(1));
  config.max_iterations = 16;
  config.strategy = RenderStrategy::Scanline;
  // Pass 0 (`1/4096`), pass 1 (`1/1024`), and pass 6 (`1x`).
  config.passes = union_masks(pass_mask(64, 1), union_masks(pass_mask(32, 1), pass_mask(1, 1)));

  let mut coordinator = RenderCoordinator::new(config);
  let mut frame_state = FrameState::new();
  let mut cursor = FrameCursor::new();

  // Settle initial render, then pan 1 (+16, 0): publish ONLY pass 0 before pan 2 arrives.
  let initial =
    exec_command(&mut coordinator, &mut frame_state, 1, RenderCommand::SetSize { size });
  run_to_completion(&mut coordinator, &mut frame_state, initial);
  drop(cursor.poll(&mut frame_state, size).expect("initial settled frame"));

  let pan1 = exec_command(
    &mut coordinator,
    &mut frame_state,
    2,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(16.0, 0.0), ..ViewTransform::default() },
    },
  );
  assert_eq!(pan1.len(), 1);
  let image = coordinator.viewport.as_ref().unwrap().current_image();
  let view = image.as_view();
  view.fill_rect(
    Rect::new(Point::new(0, 0), Size::new(16, 64)),
    fractal_core::Rgb::WHITE,
    &view.dirty_batch(64),
  );
  drop(image);
  pan1[0].task.control.set_current_pass(1);
  let pan1_pass0 = cursor.poll(&mut frame_state, size).expect("pan 1 pass 0 published");
  assert_eq!(pan1_pass0.completed_passes, 1);
  drop(pan1_pass0);

  // Pan 2 (+16, 0) yields Stage A = { pass 0 } on [0..16), followed by Stage B = { pass 1, 1x } on
  // [0..32). Completing Stage A launches Stage B immediately while Stage B is still on coarse
  // pass 1 (`1/1024`): FrameCursor::poll MUST release pass 0 immediately without stalling on pass
  // 1.
  let mut pan2_stage_a = exec_command(
    &mut coordinator,
    &mut frame_state,
    3,
    RenderCommand::TransformView {
      transform: ViewTransform { offset: Point::new(16.0, 0.0), ..ViewTransform::default() },
    },
  );
  assert_eq!(pan2_stage_a.len(), 1);
  assert_eq!(coordinator.active_stage, pass_mask(64, 1));
  let stage_a = pan2_stage_a.pop().expect("stage A worker");
  let result_a = stage_a.task.run();
  let pan2_stage_b = coordinator.complete_worker(stage_a.worker_id, result_a, &mut frame_state);
  assert_eq!(pan2_stage_b.len(), 1);
  assert_eq!(coordinator.active_stage, union_masks(pass_mask(32, 1), pass_mask(1, 1)));
  assert_eq!(pan2_stage_b[0].task.control.current_pass(), 1);

  let pan2_pass0 = cursor.poll(&mut frame_state, size).expect(
    "pass 0 must publish immediately once Stage A completes even while Stage B runs pass 1",
  );
  assert_eq!(pan2_pass0.completed_passes, 1);
  assert_eq!(pan2_pass0.pan_x, 32);
}
