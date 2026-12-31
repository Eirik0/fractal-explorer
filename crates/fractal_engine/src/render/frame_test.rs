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

#[test]
fn cropped_regions_partitions_outer_minus_inner_without_overlap() {
  let outer = Rect::new(Point::new(4, 6), Size::new(10, 8));
  assert_eq!(cropped_regions(outer, outer), [None, None, None, None]);

  let inner = Rect::new(Point::new(6, 9), Size::new(5, 3));
  let strips: Vec<Rect<u32>> = cropped_regions(outer, inner).into_iter().flatten().collect();
  assert_eq!(
    strips,
    vec![
      Rect::new(Point::new(4, 6), Size::new(10, 3)),
      Rect::new(Point::new(4, 12), Size::new(10, 2)),
      Rect::new(Point::new(4, 9), Size::new(2, 3)),
      Rect::new(Point::new(11, 9), Size::new(3, 3)),
    ]
  );

  let mut coverage = vec![0_u8; usize::try_from(outer.size.area()).unwrap()];
  for rect in strips.into_iter().chain(std::iter::once(inner)) {
    for y in rect.origin.y..(rect.origin.y + rect.size.height) {
      for x in rect.origin.x..(rect.origin.x + rect.size.width) {
        let index = ((y - outer.origin.y) * outer.size.width + (x - outer.origin.x)) as usize;
        coverage[index] += 1;
      }
    }
  }
  assert!(coverage.into_iter().all(|count| count == 1));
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
    viewport_pose,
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
    None,
    [Some(cropped_strip), None, None, None],
  );
  let update = cursor.poll(&mut state, size).expect("split completion frame");
  assert_eq!(update.pass_index, 6);
  assert_eq!(update.completed_passes, 0b11_1111);
  assert_eq!(update.splits, []);
  assert_eq!(update.completed, [cropped_strip]);

  let completed_right = OverlayRect::new(1, 9, right);
  state.complete_task([], completed_right);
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
    vec![OverlayRect::new(0, pass_1x_index, left)],
  );
  state.record_split(
    [entry(0, 1, left, &worker)],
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
    Vec::new(),
  );
  assert!(cursor.poll(&mut state, size).is_some());
  assert!(cursor.poll(&mut state, size).is_none());

  state.refresh_workers([entry(0, 1, shrunk_bounds, &worker)]);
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
    Vec::new(),
  );
  // Setting only the live cursor without any flushed tiles or completed sample progress must not
  // burn the 1-in-flight FrameAck credit on an empty initial frame.
  worker.set_current_pixel(Point::new(0, 0));
  assert!(cursor.poll(&mut state, size).is_none());

  // Flushing even one dirty pixel unlocks active streaming immediately.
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
    Vec::new(),
  );
  let view = image.as_view();
  let batch = view.dirty_batch(1);
  view.set_pixel(Point::new(0, 0), Rgb::new(12, 34, 56), &batch);
  drop(batch);
  state.complete_task([], completed_rect);
  let update = cursor.poll(&mut state, size).expect("completed idle frame");
  assert_eq!(update.completed_passes, u32::from(single_pass.bits()));
  assert_eq!(update.enabled_passes, u32::from(single_pass.bits()));
  assert!(cursor.poll(&mut state, size).is_none());

  // Advancing `acknowledged_seq` on a clamped/no-op command emits one 0-tile idle ack frame.
  state.acknowledge_seq(12);
  let update = cursor.poll(&mut state, size).expect("noop ack frame");
  assert_eq!(update.acknowledged_seq, 12);
  assert_eq!(update.tiles, []);
  state.acknowledge_seq(12);
  assert!(cursor.poll(&mut state, size).is_none());

  // A newly connected client with a fresh `FrameCursor` receives the full cached framebuffer with
  // `acknowledged_seq` reset to 0 and zero replayed historical overlay bursts.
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
    Vec::new(),
  );
  state.abort_render();
  assert!(reconnect_cursor.poll(&mut state, size).is_none());
}

#[test]
fn frame_cursor_holds_partial_coarse_first_pass_until_full_coverage_and_streams_1x_immediately() {
  let size = Size::new(16, 16);
  let bounds = Rect::new(Point::new(0, 0), size);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(0.0, 0.0), 0.25, 0.0);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();

  // Default passes start at step=64 (coarse): while any worker is still on pass 0, poll returns
  // None without draining dirty tiles; once all workers advance past pass 0, tiles flush intact.
  let fast_worker = Arc::new(TaskControl::new(500, 1, true));
  let slow_worker = Arc::new(TaskControl::new(1_000, 0, true));
  state.start_render(
    render_start(&image, 1, PassMask::DEFAULT, pose),
    [
      entry(0, 1, Rect::new(Point::new(0, 0), Size::new(8, 16)), &fast_worker),
      entry(1, 2, Rect::new(Point::new(8, 0), Size::new(8, 16)), &slow_worker),
    ],
    Vec::new(),
  );
  let view = image.as_view();
  view.set_pixel(Point::new(0, 0), Rgb::new(10, 20, 30), &view.dirty_batch(1));

  assert!(cursor.poll(&mut state, size).is_none());
  slow_worker.set_current_pass(1);
  let update = cursor.poll(&mut state, size).expect("coherent coarse frame after pass 0 completes");
  assert_eq!(update.completed_passes, 1);
  assert_eq!(update.tiles, [DirtyTile::new(bounds, 1)]);

  // Narrowest coarse pass (step=2, pass index 5) also holds until pass 5 finishes.
  let pass_quarter = pass_mask(2, 1);
  let pass_1x = pass_mask(1, 1);
  let quarter_index = u8::try_from(pass_quarter.first_pass()).unwrap();
  let native_index = u8::try_from(pass_1x.first_pass()).unwrap();
  let quarter_worker = Arc::new(TaskControl::new(500, quarter_index, true));
  let quarter_passes = union_masks(pass_quarter, pass_1x);
  state.start_render(
    render_start(&image, 2, quarter_passes, pose),
    [entry(0, 3, bounds, &quarter_worker)],
    Vec::new(),
  );
  assert!(cursor.poll(&mut state, size).is_none());
  quarter_worker.set_current_pass(native_index);
  let quarter_update =
    cursor.poll(&mut state, size).expect("frame published after step=2 completes");
  assert_eq!(quarter_update.completed_passes, u32::from(pass_quarter.bits()));

  // Single coarse pass only (step=64): publishes cleanly once render completes (idle).
  let coarse_only = pass_mask(64, 1);
  let single_coarse_worker = Arc::new(TaskControl::new(100, 0, true));
  state.start_render(
    render_start(&image, 3, coarse_only, pose),
    [entry(0, 4, bounds, &single_coarse_worker)],
    Vec::new(),
  );
  assert!(cursor.poll(&mut state, size).is_none());
  state.complete_task([], OverlayRect::new(0, 0, bounds));
  let idle_coarse = cursor.poll(&mut state, size).expect("completed single coarse pass publishes");
  assert_eq!(idle_coarse.completed_passes, u32::from(coarse_only.bits()));

  // Fine-only passes starting at 1x (step=1, pass index 6) bypass the coarse gate and stream live.
  let fine_worker = Arc::new(TaskControl::new(500, native_index, true));
  state.start_render(
    render_start(&image, 4, pass_1x, pose),
    [entry(0, 5, bounds, &fine_worker)],
    Vec::new(),
  );
  let fine_batch = view.dirty_batch(1);
  view.set_pixel(Point::new(1, 1), Rgb::new(40, 50, 60), &fine_batch);
  drop(fine_batch);
  let fine_update = cursor.poll(&mut state, size).expect("1x-only render streams immediately");
  assert_eq!(fine_update.completed_passes, 0);
  assert_eq!(fine_update.tiles, [DirtyTile::new(bounds, 1)]);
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

  // Stage 1 (1x only): left half is done (removed), right half has 96 of 128 samples remaining
  // (total 256 -> 160 done -> floor(160 * 255 / 256) = 159), while future AA passes stay at 0.
  let slow_worker = Arc::new(TaskControl::new(96, u8::try_from(native_index).unwrap(), true));
  state.start_render(
    render_start(&image, 1, passes, pose),
    [entry(1, 2, right, &slow_worker)],
    Vec::new(),
  );

  let stage1 = cursor.poll(&mut state, size).expect("stage 1 active progress frame");
  let mut expected_stage1 = [0_u8; PASS_COUNT];
  expected_stage1[native_index] = 159;
  assert_eq!(stage1.pass_progress, expected_stage1);
  assert_eq!(stage1.completed_passes, 0);
  assert!(cursor.poll(&mut state, size).is_none());

  // Even 1 remaining sample on 1x must stay strictly below 255 (never prematurely 100%).
  slow_worker.set_samples_remaining(1);
  let almost_1x = cursor.poll(&mut state, size).expect("single remaining sample stays < 255");
  assert_eq!(almost_1x.pass_progress[native_index], 254);

  // Stage 2 (4x + 16x): prior stage 1x reports 255 while Stage 2 computes live 4x/16x progress.
  // Left half (128 px) is halfway through 4x (256 remaining) + full 16x (2,048).
  // Right half (128 px) is at start of 4x (512 remaining) + full 16x (2,048).
  let aa_stage = passes.next_stage(passes.first_stage()).expect("AA stage follows 1x");
  let fast_aa = Arc::new(TaskControl::new(256 + 2_048, u8::try_from(quad_index).unwrap(), true));
  let slow_aa = Arc::new(TaskControl::new(512 + 2_048, u8::try_from(quad_index).unwrap(), true));
  state.advance_stage(aa_stage, [entry(0, 3, left, &fast_aa), entry(1, 4, right, &slow_aa)]);

  let stage2 = cursor.poll(&mut state, size).expect("stage 2 active progress frame");
  // 1x (completed in Stage 1): 255.
  // 4x: 1024 total, 768 remaining -> 256 done -> floor(256 * 255 / 1024) = 63.
  // 16x: 4096 total, 4096 remaining -> 0.
  let mut expected_stage2 = [0_u8; PASS_COUNT];
  expected_stage2[native_index] = u8::MAX;
  expected_stage2[quad_index] = 63;
  assert_eq!(stage2.pass_progress, expected_stage2);
  assert_eq!(stage2.completed_passes, u32::from(native_pass.bits()));
  assert!(cursor.poll(&mut state, size).is_none());

  // Advancing samples_remaining without moving cursor or dirty tiles invalidates the watermark.
  fast_aa.set_samples_remaining(1 + 2_048);
  let near_done = cursor.poll(&mut state, size).expect("progress update emits frame");
  // 4x: 1024 total, 513 remaining -> 511 done -> floor(511 * 255 / 1024) = 127.
  assert_eq!(near_done.pass_progress[native_index], u8::MAX);
  assert_eq!(near_done.pass_progress[quad_index], 127);

  // Once all workers complete, every enabled pass reports 255 while disabled passes remain 0.
  state.complete_task([], OverlayRect::new(0, u32::try_from(fine_aa_index).unwrap(), left));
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

  // Idle state without an image never arms the latch.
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
    Vec::new(),
  );

  // Stale expected_size must disarm instead of arming on a non-matching viewport.
  assert!(cursor.poll_with_wake(&mut state, Size::new(32, 32), &latch).is_none());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 0);

  // Active render with matching size and 0 dirty tiles suppresses publication and leaves latch
  // armed.
  assert!(cursor.poll_with_wake(&mut state, size, &latch).is_none());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 1);

  // Publishing a dirty frame disarms the latch so triggers do not wake while a frame is in flight.
  {
    let view = image.as_view();
    let batch = view.dirty_batch(1);
    view.set_pixel(Point::new(0, 0), Rgb::new(1, 2, 3), &batch);
  }
  assert!(cursor.poll_with_wake(&mut state, size, &latch).is_some());
  latch.trigger();
  assert_eq!(wakes.load(Ordering::Relaxed), 1);
}
