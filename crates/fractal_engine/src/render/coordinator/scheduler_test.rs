use std::sync::Arc;

use fractal_core::{Point, Rect, Size, TaskControl};

use super::*;
use crate::render::testing::pass_masks::pass_mask;

fn insert_active_task_with_size(
  scheduler: &mut WorkerScheduler,
  worker_id: usize,
  size: Size<u32>,
  control: Arc<TaskControl>,
) {
  let task_id = scheduler.allocate_task_id();
  assert!(scheduler.active_tasks[worker_id].is_none());
  scheduler.active_count += 1;
  scheduler.active_tasks[worker_id] =
    Some(ActiveTask { control, bounds: Rect::new(Point::new(0, 0), size), task_id });
}

fn insert_active_task(
  scheduler: &mut WorkerScheduler,
  worker_id: usize,
  control: Arc<TaskControl>,
) {
  insert_active_task_with_size(scheduler, worker_id, Size::new(16, 16), control);
}

#[test]
fn schedule_splits_skips_already_splitting_tasks_and_respects_thread_cap() {
  let mut scheduler = WorkerScheduler::new(4);
  let active_stage = PassMask::DEFAULT.first_stage();

  let control_0 = Arc::new(TaskControl::new(1_000, 0, true));
  let control_1 = Arc::new(TaskControl::new(500, 0, true));
  insert_active_task(&mut scheduler, 0, Arc::clone(&control_0));
  insert_active_task(&mut scheduler, 1, Arc::clone(&control_1));

  scheduler.schedule_splits(active_stage, 4);
  assert!(control_0.has_pending_split());
  assert!(control_1.has_pending_split());

  let control_2 = Arc::new(TaskControl::new(9_000, 0, true));
  insert_active_task(&mut scheduler, 2, Arc::clone(&control_2));
  scheduler.schedule_splits(active_stage, 4);
  assert!(!control_2.has_pending_split());
}

#[test]
fn schedule_splits_arms_coarse_stragglers_after_ready_tasks_and_skips_indivisible_cases() {
  let mut scheduler = WorkerScheduler::new(4);
  let active_stage = PassMask::DEFAULT.first_stage();
  let pass_1x_index = u8::try_from(pass_mask(1, 1).first_pass()).unwrap();
  let ready_small = Arc::new(TaskControl::new(200, pass_1x_index, true));
  let coarse_big = Arc::new(TaskControl::new(10_000, 0, false));
  insert_active_task(&mut scheduler, 0, Arc::clone(&ready_small));
  insert_active_task(&mut scheduler, 1, Arc::clone(&coarse_big));
  // One idle slot splits the already-ready task before arming a coarse straggler.
  scheduler.schedule_splits(active_stage, 3);
  assert!(ready_small.has_pending_split() && ready_small.is_interrupted());
  assert!(!coarse_big.has_pending_split());

  // With a 2nd idle slot, the larger coarse straggler is armed while single-pixel and final-pixel
  // tasks are skipped.
  let mut single_and_final = WorkerScheduler::new(4);
  let single_pixel = Arc::new(TaskControl::new(10_000, 0, false));
  let final_pixel = Arc::new(TaskControl::new(
    PASSES[active_stage.last_pass()].samples_per_pixel(),
    pass_1x_index,
    true,
  ));
  let coarse_small = Arc::new(TaskControl::new(500, 0, false));
  insert_active_task_with_size(
    &mut single_and_final,
    0,
    Size::new(1, 1),
    Arc::clone(&single_pixel),
  );
  insert_active_task(&mut single_and_final, 1, Arc::clone(&final_pixel));
  insert_active_task(&mut single_and_final, 2, Arc::clone(&coarse_small));
  single_and_final.schedule_splits(active_stage, 4);
  assert!(!single_pixel.has_pending_split());
  assert!(!final_pixel.has_pending_split());
  assert!(coarse_small.has_pending_split() && !coarse_small.is_interrupted());

  // Largest coarse straggler wins when competing for one idle slot; coarse-only stages still split
  // already-ready tasks while never arming coarse-locked stragglers.
  let mut coarse_only = WorkerScheduler::new(4);
  let coarse_stage = PassMask::try_new(1 << 0).unwrap();
  let c0 = Arc::new(TaskControl::new(500, 0, false));
  let c1 = Arc::new(TaskControl::new(2_000, 0, false));
  insert_active_task(&mut coarse_only, 0, Arc::clone(&c0));
  insert_active_task(&mut coarse_only, 1, Arc::clone(&c1));
  coarse_only.schedule_splits(coarse_stage, 3);
  assert!(!c0.has_pending_split() && !c1.has_pending_split());

  coarse_only.schedule_splits(active_stage, 3);
  assert!(!c0.has_pending_split() && c1.has_pending_split());

  let mut coarse_only_ready = WorkerScheduler::new(4);
  let ready_coarse = Arc::new(TaskControl::new(500, 0, true));
  insert_active_task(&mut coarse_only_ready, 0, Arc::clone(&ready_coarse));
  coarse_only_ready.schedule_splits(coarse_stage, 2);
  assert!(ready_coarse.has_pending_split() && ready_coarse.is_interrupted());
}
