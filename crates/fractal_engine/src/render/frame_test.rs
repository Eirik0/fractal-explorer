use std::sync::atomic::{AtomicUsize, Ordering};

use fractal_core::Rgb;

use super::super::testing::pass_masks::{pass_mask, union_masks};
use super::*;

#[test]
fn union_adjacent_rects_vertical_and_horizontal_bounds() {
  let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
  let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
  assert_eq!(union_adjacent_rects(left, right), Rect::new(Point::new(0, 0), Size::new(20, 10)));

  let top = Rect::new(Point::new(10, 0), Size::new(10, 5));
  let bottom = Rect::new(Point::new(10, 5), Size::new(10, 5));
  assert_eq!(union_adjacent_rects(top, bottom), Rect::new(Point::new(10, 0), Size::new(10, 10)));
}

#[test]
#[should_panic(expected = "split bounds must share an exact vertical or horizontal seam")]
fn union_adjacent_rects_rejects_reversed_bounds() {
  let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
  let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
  std::hint::black_box(union_adjacent_rects(right, left));
}

#[test]
#[should_panic(expected = "split bounds must share an exact vertical or horizontal seam")]
fn union_adjacent_rects_rejects_vertical_gap() {
  let top = Rect::new(Point::new(0, 0), Size::new(10, 4));
  let bottom = Rect::new(Point::new(0, 6), Size::new(10, 4));
  std::hint::black_box(union_adjacent_rects(top, bottom));
}

fn assert_first_pixel(image: &SafeImage, expected: Rgb) {
  let mut pixel = Vec::with_capacity(4);
  image.append_rect_strided_le_bytes(Rect::new(Point::new(0, 0), Size::new(1, 1)), 1, &mut pixel);
  assert_eq!(pixel.as_slice(), expected.to_u32().to_le_bytes());
}

fn entry(
  worker_id: u32,
  task_id: u32,
  bounds: Rect<u32>,
  control: &Arc<TaskControl>,
) -> ActiveWorkerEntry {
  ActiveWorkerEntry { worker_id, task_id, bounds, control: Arc::clone(control) }
}

fn render_start(
  image: &Arc<SafeImage>,
  acknowledged_seq: u32,
  passes: PassMask,
  viewport_pose: ViewportPose,
) -> RenderStart {
  RenderStart {
    image: Arc::clone(image),
    acknowledged_seq,
    passes,
    stage_passes: passes.first_stage(),
    valid_rects: ValidRects::empty(),
    viewport_pose,
    surface_epoch: 1,
    pan_x: 0,
    pan_y: 0,
  }
}

#[test]
fn frame_state_and_cursor_lifecycle_dirty_tiles_and_min_pass() {
  let size = Size::new(16, 16);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::default();

  assert!(cursor.poll(&mut state, size).is_none());
  assert!(!state.can_publish_live_updates(size));

  let left = Rect::new(Point::new(0, 0), Size::new(8, 16));
  let right = Rect::new(Point::new(8, 0), Size::new(8, 16));
  let split_left = OverlayRect::new(0, 0, left);
  let split_right = OverlayRect::new(1, 0, right);
  let fast_worker = Arc::new(TaskControl::new(500, 6, true));
  let slow_worker = Arc::new(TaskControl::new(1_000, 2, true));
  state.start_render(
    render_start(&image, 11, PassMask::DEFAULT, pose),
    [entry(0, 1, left, &fast_worker), entry(1, 2, right, &slow_worker)],
    &[],
    vec![split_left, split_right],
  );
  assert!(state.can_publish_live_updates(size));
  assert!(cursor.poll(&mut state, Size::new(8, 8)).is_none());

  let view = image.as_view();
  let batch = view.dirty_batch(1);
  view.set_pixel(Point::new(0, 0), Rgb::new(12, 34, 56), &batch);
  drop(batch);

  let update = cursor.poll(&mut state, size).expect("initial active frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.acknowledged_seq, 11);
  assert_eq!(update.pass_index, 2);
  assert_eq!(update.completed_passes, 0b11);
  assert_eq!(update.enabled_passes, u32::from(PassMask::DEFAULT.bits()));
  assert_eq!(update.viewport_pose, pose);
  assert_eq!(update.surface_epoch, 1);
  assert_eq!(update.pan_x, 0);
  assert_eq!(update.pan_y, 0);
  assert_eq!(
    update.workers,
    [
      ActiveWorker { worker_id: 0, pass_index: 6, task_id: 1, bounds: left, cursor: None },
      ActiveWorker { worker_id: 1, pass_index: 2, task_id: 2, bounds: right, cursor: None },
    ]
  );
  assert_eq!(update.splits, [split_left, split_right]);
  assert_eq!(update.completed, []);
  assert_eq!(update.tiles, [DirtyTile::new(Rect::new(Point::new(0, 0), size), 1)]);
  assert_first_pixel(&update.image, Rgb::new(12, 34, 56));
  assert!(cursor.poll(&mut state, size).is_none());

  slow_worker.set_current_pass(4);
  let update = cursor.poll(&mut state, size).expect("pass advance frame");
  assert_eq!(update.pass_index, 4);
  assert_eq!(update.completed_passes, 0b1111);
  assert_eq!(update.tiles, []);

  let cropped_strip = OverlayRect::new(0, 9, Rect::new(Point::new(0, 0), Size::new(8, 4)));
  state.record_split(
    [entry(0, 1, left, &fast_worker)],
    &[],
    None,
    [Some(cropped_strip), None, None, None],
  );
  let update = cursor.poll(&mut state, size).expect("split completion frame");
  assert_eq!(update.pass_index, 6);
  assert_eq!(update.completed_passes, 0b11_1111);
  assert_eq!(update.splits, []);
  assert_eq!(update.completed, [cropped_strip]);

  let completed_right = OverlayRect::new(1, 9, right);
  state.refresh_after_completion([], &[], &ValidRects::empty(), Some(completed_right));
  assert!(!state.can_publish_live_updates(size));
  let update = cursor.poll(&mut state, size).expect("final idle frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.pass_index, 9);
  assert_eq!(update.completed_passes, u32::from(PassMask::DEFAULT.bits()));
  assert_eq!(update.completed, [completed_right]);
  assert!(cursor.poll(&mut state, size).is_none());
}

#[test]
fn frame_state_begin_session_clears_unpolled_overlays_mid_render() {
  let size = Size::new(16, 16);
  let left = Rect::new(Point::new(0, 0), Size::new(8, 16));
  let image = Arc::new(SafeImage::new(size));
  let view = image.as_view();
  view.set_pixel(Point::new(0, 0), Rgb::new(1, 2, 3), &view.dirty_batch(1));
  drop(view);
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let pass_1x = pass_mask(1, 1);
  let pass_1x_index = u32::try_from(pass_1x.first_pass()).unwrap();
  let worker = Arc::new(TaskControl::new(128, u8::try_from(pass_1x_index).unwrap(), true));
  let mut state = FrameState::new();
  state.start_render(
    render_start(&image, 11, pass_1x, pose),
    [entry(0, 1, left, &worker)],
    &[],
    vec![OverlayRect::new(0, pass_1x_index, left)],
  );
  state.record_split(
    [entry(0, 1, left, &worker)],
    &[],
    Some([OverlayRect::new(0, pass_1x_index, left), OverlayRect::new(1, pass_1x_index, left)]),
    [Some(OverlayRect::new(0, pass_1x_index, left)), None, None, None],
  );
  state.begin_session();

  let mut handoff_cursor = FrameCursor::new();
  let update = handoff_cursor.poll(&mut state, size).expect("handoff frame");
  assert_eq!(update.acknowledged_seq, 0);
  assert_eq!(update.splits, []);
  assert_eq!(update.completed, []);
  assert_eq!(update.workers.len(), 1);
  assert_eq!(update.tiles, [DirtyTile::new(Rect::new(Point::new(0, 0), size), 1)]);
}

#[test]
fn frame_watermark_invalidates_when_active_worker_bounds_change_without_dirty_tiles() {
  let size = Size::new(16, 16);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();
  let pass_1x = pass_mask(1, 1);
  let worker = Arc::new(TaskControl::new(128, u8::try_from(pass_1x.first_pass()).unwrap(), true));
  let initial_bounds = Rect::new(Point::new(0, 0), size);
  let shrunk_bounds = Rect::new(Point::new(0, 4), Size::new(16, 12));

  state.start_render(
    render_start(&image, 1, pass_1x, pose),
    [entry(0, 1, initial_bounds, &worker)],
    &[],
    Vec::new(),
  );
  assert!(cursor.poll(&mut state, size).is_some());
  assert!(cursor.poll(&mut state, size).is_none());

  state.refresh_workers([entry(0, 1, shrunk_bounds, &worker)], &[]);
  let update = cursor.poll(&mut state, size).expect("bounds change emits active frame");
  assert_eq!(update.workers[0].bounds, shrunk_bounds);
  assert_eq!(update.tiles, []);
  assert!(cursor.poll(&mut state, size).is_none());
}

#[test]
fn frame_cursor_suppresses_empty_initial_active_frame_without_progress() {
  let size = Size::new(16, 16);
  let bounds = Rect::new(Point::new(0, 0), size);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let single_pass = pass_mask(1, 1);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();
  let worker =
    Arc::new(TaskControl::new(256, u8::try_from(single_pass.first_pass()).unwrap(), true));

  state.start_render(
    render_start(&image, 1, single_pass, pose),
    [entry(0, 1, bounds, &worker)],
    &[],
    Vec::new(),
  );
  worker.set_current_pixel(Point::new(0, 0));
  assert!(cursor.poll(&mut state, size).is_none());

  let view = image.as_view();
  let batch = view.dirty_batch(1);
  view.set_pixel(Point::new(0, 0), Rgb::new(1, 2, 3), &batch);
  drop(batch);
  let active_update = cursor.poll(&mut state, size).expect("first dirty tile unlocks streaming");
  assert_eq!(active_update.tiles, [DirtyTile::new(bounds, 1)]);
}

#[test]
fn frame_state_idle_ack_reconnect_refresh_and_abort() {
  let size = Size::new(16, 16);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();
  let single_pass = pass_mask(1, 1);
  let pass_1x_index = u32::try_from(single_pass.first_pass()).unwrap();
  let worker = Arc::new(TaskControl::new(128, u8::try_from(pass_1x_index).unwrap(), true));
  let bounds = Rect::new(Point::new(0, 0), size);
  let completed_rect = OverlayRect::new(0, pass_1x_index, bounds);

  state.start_render(
    render_start(&image, 11, single_pass, pose),
    [entry(0, 1, bounds, &worker)],
    &[],
    Vec::new(),
  );
  let view = image.as_view();
  let batch = view.dirty_batch(1);
  view.set_pixel(Point::new(0, 0), Rgb::new(12, 34, 56), &batch);
  drop(batch);
  state.refresh_after_completion([], &[], &ValidRects::empty(), Some(completed_rect));
  let update = cursor.poll(&mut state, size).expect("completed idle frame");
  assert_eq!(update.completed_passes, u32::from(single_pass.bits()));
  assert_eq!(update.enabled_passes, u32::from(single_pass.bits()));
  assert!(cursor.poll(&mut state, size).is_none());

  state.acknowledge_seq(12);
  let update = cursor.poll(&mut state, size).expect("noop ack");
  assert_eq!(update.acknowledged_seq, 12);
  assert_eq!(update.tiles, []);
  state.acknowledge_seq(12);
  assert!(cursor.poll(&mut state, size).is_none());

  state.begin_session();
  let mut reconnect_cursor = FrameCursor::new();
  let update = reconnect_cursor.poll(&mut state, size).expect("reconnect refresh frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.acknowledged_seq, 0);
  assert_eq!(update.splits, []);
  assert_eq!(update.completed, []);
  assert_eq!(update.tiles, [DirtyTile::new(bounds, 1)]);
  assert_first_pixel(&update.image, Rgb::new(12, 34, 56));
  assert!(reconnect_cursor.poll(&mut state, size).is_none());

  state.start_render(
    render_start(&image, 13, single_pass, pose),
    [entry(0, 2, bounds, &worker)],
    &[],
    Vec::new(),
  );
  state.abort_render();
  assert!(reconnect_cursor.poll(&mut state, size).is_none());
}

#[test]
fn frame_cursor_holds_coarse_first_pass_until_complete_and_tracks_published_rollback() {
  let size = Size::new(128, 64);
  let left = Rect::new(Point::new(0, 0), Size::new(64, 64));
  let right = Rect::new(Point::new(64, 0), Size::new(64, 64));
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let mut state = FrameState::new();
  assert_eq!(state.render_id(), 0);
  let mut cursor = FrameCursor::new();

  let fast_worker = Arc::new(TaskControl::new(500, 1, true));
  let slow_worker = Arc::new(TaskControl::new(1_000, 0, true));
  state.start_render(
    render_start(&image, 1, PassMask::DEFAULT, pose),
    [entry(0, 1, left, &fast_worker), entry(1, 2, right, &slow_worker)],
    &[],
    Vec::new(),
  );
  assert_eq!(state.render_id(), 1);
  assert_eq!(state.published_completed_passes(), 0);

  let view = image.as_view();
  view.fill_rect(left, Rgb::new(10, 20, 30), &view.dirty_batch(64));
  assert!(cursor.poll(&mut state, size).is_none());

  view.fill_rect(right, Rgb::new(40, 50, 60), &view.dirty_batch(64));
  slow_worker.set_current_pass(1);
  let coherent = cursor.poll(&mut state, size).expect("coherent pass 0 frame");
  assert_eq!(coherent.completed_passes, 1);
  assert_eq!(coherent.tiles, [DirtyTile::new(Rect::new(Point::new(0, 0), size), 64)]);
  assert_eq!(state.published_completed_passes(), 1);

  state.rollback_last_publish();
  assert_eq!(state.published_completed_passes(), 0);

  // `begin_session` sets `needs_full_sync`; a new-epoch render clears it and advances `render_id`.
  state.begin_session();
  assert!(state.needs_full_sync());
  let mut next_epoch_start = render_start(&image, 2, PassMask::DEFAULT, pose);
  next_epoch_start.surface_epoch = 2;
  state.start_render(next_epoch_start, [entry(0, 3, left, &fast_worker)], &[], Vec::new());
  assert_eq!(state.render_id(), 2);
  assert!(!state.needs_full_sync());
}

#[test]
#[should_panic(expected = "same-epoch pan render cannot start before full session sync")]
fn start_render_rejects_same_epoch_while_full_session_sync_is_pending() {
  let size = Size::new(64, 64);
  let bounds = Rect::new(Point::new(0, 0), size);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let worker = Arc::new(TaskControl::new(64, 0, true));
  let mut state = FrameState::new();
  state.start_render(
    render_start(&image, 1, PassMask::DEFAULT, pose),
    [entry(0, 1, bounds, &worker)],
    &[],
    Vec::new(),
  );
  state.begin_session();
  state.start_render(
    render_start(&image, 2, PassMask::DEFAULT, pose),
    [entry(0, 2, bounds, &worker)],
    &[],
    Vec::new(),
  );
}

#[test]
fn frame_cursor_computes_per_pass_sample_progress_across_concurrent_workers_and_idle() {
  let size = Size::new(16, 16);
  let left = Rect::new(Point::new(0, 0), Size::new(8, 16));
  let right = Rect::new(Point::new(8, 0), Size::new(8, 16));
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let native_pass = pass_mask(1, 1);
  let quad_pass = pass_mask(1, 2);
  let fine_aa_pass = pass_mask(1, 4);
  let native_index = native_pass.first_pass();
  let quad_index = quad_pass.first_pass();
  let fine_aa_index = fine_aa_pass.first_pass();
  let passes = union_masks(union_masks(native_pass, quad_pass), fine_aa_pass);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();

  let slow_worker = Arc::new(TaskControl::new(96, u8::try_from(native_index).unwrap(), true));
  state.start_render(
    render_start(&image, 1, passes, pose),
    [entry(1, 2, right, &slow_worker)],
    &[],
    Vec::new(),
  );

  let stage1 = cursor.poll(&mut state, size).expect("stage 1 active progress frame");
  let mut expected_stage1 = [0_u8; PASS_COUNT];
  expected_stage1[native_index] = 159;
  assert_eq!(stage1.pass_progress, expected_stage1);
  assert_eq!(stage1.completed_passes, 0);
  assert!(cursor.poll(&mut state, size).is_none());

  slow_worker.set_samples_remaining(1);
  let almost_1x = cursor.poll(&mut state, size).expect("single remaining sample stays < 255");
  assert_eq!(almost_1x.pass_progress[native_index], 254);

  let mut stage1_valid = ValidRects::empty();
  stage1_valid.record_stage_completed(passes.first_stage(), size);
  let aa_stage = stage1_valid.next_stage(passes, size).expect("AA stage follows 1x").stage;
  let fast_aa = Arc::new(TaskControl::new(256 + 2_048, u8::try_from(quad_index).unwrap(), true));
  let slow_aa = Arc::new(TaskControl::new(512 + 2_048, u8::try_from(quad_index).unwrap(), true));
  state.advance_stage(
    aa_stage,
    &stage1_valid,
    [entry(0, 3, left, &fast_aa), entry(1, 4, right, &slow_aa)],
    &[],
  );

  let stage2 = cursor.poll(&mut state, size).expect("stage 2 active progress frame");
  let mut expected_stage2 = [0_u8; PASS_COUNT];
  expected_stage2[native_index] = u8::MAX;
  expected_stage2[quad_index] = 63;
  assert_eq!(stage2.pass_progress, expected_stage2);
  assert_eq!(stage2.completed_passes, u32::from(native_pass.bits()));
  assert!(cursor.poll(&mut state, size).is_none());

  fast_aa.set_samples_remaining(1 + 2_048);
  let near_done = cursor.poll(&mut state, size).expect("progress update emits frame");
  assert_eq!(near_done.pass_progress[native_index], u8::MAX);
  assert_eq!(near_done.pass_progress[quad_index], 127);

  state.refresh_after_completion(
    [],
    &[],
    &stage1_valid,
    Some(OverlayRect::new(0, u32::try_from(fine_aa_index).unwrap(), left)),
  );
  let idle = cursor.poll(&mut state, size).expect("idle frame sets enabled passes to 255");
  let mut expected_idle = [0_u8; PASS_COUNT];
  expected_idle[native_index] = u8::MAX;
  expected_idle[quad_index] = u8::MAX;
  expected_idle[fine_aa_index] = u8::MAX;
  assert_eq!(idle.pass_progress, expected_idle);
}

#[test]
fn poll_with_wake_arms_only_for_live_matching_size_and_disarms_stale_or_published_polls() {
  let wakes = Arc::new(AtomicUsize::new(0));
  let latch = FrameWakeLatch::new({
    let wakes = Arc::clone(&wakes);
    move || {
      wakes.fetch_add(1, Ordering::Relaxed);
    }
  });
  let size = Size::new(16, 16);
  let passes = pass_mask(1, 1);
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 1.0, 0.0);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();

  assert!(cursor.poll_with_wake(&mut state, size, &latch).is_none());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 0);

  let image = Arc::new(SafeImage::new(size));
  let control = Arc::new(TaskControl::new(256, u8::try_from(passes.first_pass()).unwrap(), false));
  state.start_render(
    render_start(&image, 1, passes, pose),
    [ActiveWorkerEntry {
      worker_id: 0,
      task_id: 1,
      bounds: Rect::new(Point::new(0, 0), size),
      control: Arc::clone(&control),
    }],
    &[],
    Vec::new(),
  );

  assert!(cursor.poll_with_wake(&mut state, Size::new(32, 32), &latch).is_none());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 0);

  assert!(cursor.poll_with_wake(&mut state, size, &latch).is_none());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 1);

  {
    let view = image.as_view();
    let batch = view.dirty_batch(1);
    view.set_pixel(Point::new(0, 0), Rgb::new(1, 2, 3), &batch);
  }
  assert!(cursor.poll_with_wake(&mut state, size, &latch).is_some());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 1);
}
