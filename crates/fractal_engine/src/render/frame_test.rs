use fractal_core::Rgb;

use super::*;

#[test]
fn split_line_between_vertical_and_horizontal_bounds() {
  let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
  let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
  assert_eq!(
    SplitLine::between_and_union(left, right),
    (
      SplitLine { start: Point::new(10, 0), end: Point::new(10, 10) },
      Rect::new(Point::new(0, 0), Size::new(20, 10))
    )
  );

  let top = Rect::new(Point::new(10, 0), Size::new(10, 5));
  let bottom = Rect::new(Point::new(10, 5), Size::new(10, 5));
  assert_eq!(
    SplitLine::between_and_union(top, bottom),
    (
      SplitLine { start: Point::new(10, 5), end: Point::new(20, 5) },
      Rect::new(Point::new(10, 0), Size::new(10, 10))
    )
  );
}

#[test]
#[should_panic(expected = "split bounds must share an exact vertical or horizontal seam")]
fn split_line_between_rejects_reversed_bounds() {
  let left = Rect::new(Point::new(0, 0), Size::new(10, 10));
  let right = Rect::new(Point::new(10, 0), Size::new(10, 10));
  std::hint::black_box(SplitLine::between(right, left));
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
        let idx = ((y - outer.origin.y) * outer.size.width + (x - outer.origin.x)) as usize;
        coverage[idx] += 1;
      }
    }
  }
  assert!(coverage.into_iter().all(|count| count == 1));
}

#[test]
fn frame_state_and_cursor_lifecycle_dirty_tiles_and_min_pass() {
  let size = Size::new(16, 16);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(-2.0, 2.0), 0.25);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::default();

  assert!(cursor.poll(&state, size).is_none());
  assert!(!state.has_active_render());

  let left = Rect::new(Point::new(0, 0), Size::new(8, 16));
  let right = Rect::new(Point::new(8, 0), Size::new(8, 16));
  let split = SplitLine::between(left, right);
  let fast_worker = Arc::new(TaskControl::new(500, 5, true));
  let slow_worker = Arc::new(TaskControl::new(1_000, 2, true));
  state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 11,
      passes: PassMask::DEFAULT,
      viewport_pose: pose,
    },
    [Arc::clone(&fast_worker), Arc::clone(&slow_worker)],
    vec![split],
  );
  assert!(state.has_active_render());
  assert!(cursor.poll(&state, Size::new(8, 8)).is_none());

  let view = image.as_view();
  let batch = view.dirty_batch();
  view.set_pixel(Point::new(0, 0), Rgb::new(12, 34, 56), &batch);
  drop(batch);

  let update = cursor.poll(&state, size).expect("initial active frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.acknowledged_seq, 11);
  assert_eq!(update.pass_index, 2);
  assert_eq!(update.completed_passes, 0b11);
  assert_eq!(update.enabled_passes, u32::from(PassMask::DEFAULT.bits()));
  assert_eq!(update.viewport_pose, pose);
  assert_eq!(update.splits, [split]);
  assert_eq!(update.completed, []);
  assert_eq!(update.tiles, [Rect::new(Point::new(0, 0), size)]);
  let mut pixel = [[0_u8; 4]; 1];
  update.image.copy_rect_le_bytes(Rect::new(Point::new(0, 0), Size::new(1, 1)), &mut pixel);
  assert_eq!(pixel[0], Rgb::new(12, 34, 56).to_u32().to_le_bytes());
  assert!(cursor.poll(&state, size).is_none());

  slow_worker.set_current_pass(4);
  let update = cursor.poll(&state, size).expect("pass advance frame");
  assert_eq!(update.pass_index, 4);
  assert_eq!(update.completed_passes, 0b1111);
  assert_eq!(update.tiles, []);

  let cropped_strip = Rect::new(Point::new(0, 0), Size::new(8, 4));
  state.record_split([Arc::clone(&fast_worker)], None, [Some(cropped_strip), None, None, None]);
  let update = cursor.poll(&state, size).expect("split completion frame");
  assert_eq!(update.pass_index, 5);
  assert_eq!(update.completed_passes, 0b1_1111);
  assert_eq!(update.splits, []);
  assert_eq!(update.completed, [cropped_strip]);

  // Mid-render session handoff gives a fresh `FrameCursor` the full cumulative overlay history,
  // resets `acknowledged_seq` to 0, and marks all tiles dirty.
  state.begin_session();
  let mut handoff_cursor = FrameCursor::new();
  let update = handoff_cursor.poll(&state, size).expect("handoff frame");
  assert_eq!(update.acknowledged_seq, 0);
  assert_eq!(update.splits, [split]);
  assert_eq!(update.completed, [cropped_strip]);
  assert_eq!(update.tiles, [Rect::new(Point::new(0, 0), size)]);

  state.complete_task([], right);
  assert!(!state.has_active_render());
  let update = handoff_cursor.poll(&state, size).expect("final idle frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.pass_index, 8);
  assert_eq!(update.completed_passes, u32::from(PassMask::DEFAULT.bits()));
  assert_eq!(update.completed, [right]);
  assert!(handoff_cursor.poll(&state, size).is_none());
}

#[test]
fn frame_state_idle_ack_reconnect_refresh_and_abort() {
  let size = Size::new(16, 16);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(-2.0, 2.0), 0.25);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();
  let worker = Arc::new(TaskControl::new(500, 5, true));
  let bounds = Rect::new(Point::new(0, 0), size);
  let single_pass = PassMask::try_new(1 << 5).unwrap();

  state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 11,
      passes: single_pass,
      viewport_pose: pose,
    },
    [Arc::clone(&worker)],
    Vec::new(),
  );
  let view = image.as_view();
  let batch = view.dirty_batch();
  view.set_pixel(Point::new(0, 0), Rgb::new(12, 34, 56), &batch);
  drop(batch);
  state.complete_task([], bounds);
  let update = cursor.poll(&state, size).expect("completed idle frame");
  assert_eq!(update.completed_passes, 1 << 5);
  assert_eq!(update.enabled_passes, 1 << 5);
  assert!(cursor.poll(&state, size).is_none());

  // Advancing `acknowledged_seq` on a clamped/no-op command emits one 0-tile idle ack frame.
  state.acknowledge_seq(12);
  let update = cursor.poll(&state, size).expect("noop ack frame");
  assert_eq!(update.acknowledged_seq, 12);
  assert_eq!(update.tiles, []);
  state.acknowledge_seq(12);
  assert!(cursor.poll(&state, size).is_none());

  // A newly connected client with a fresh `FrameCursor` receives the full cached framebuffer and
  // overlay history with `acknowledged_seq` reset to 0.
  state.begin_session();
  let mut reconnect_cursor = FrameCursor::new();
  let update = reconnect_cursor.poll(&state, size).expect("reconnect refresh frame");
  assert_eq!(update.render_id, 1);
  assert_eq!(update.acknowledged_seq, 0);
  assert_eq!(update.completed, [bounds]);
  assert_eq!(update.tiles, [bounds]);
  let mut pixel = [[0_u8; 4]; 1];
  update.image.copy_rect_le_bytes(Rect::new(Point::new(0, 0), Size::new(1, 1)), &mut pixel);
  assert_eq!(pixel[0], Rgb::new(12, 34, 56).to_u32().to_le_bytes());
  assert!(reconnect_cursor.poll(&state, size).is_none());

  state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 13,
      passes: single_pass,
      viewport_pose: pose,
    },
    [Arc::clone(&worker)],
    Vec::new(),
  );
  state.abort_render();
  assert!(reconnect_cursor.poll(&state, size).is_none());
}

#[test]
fn frame_cursor_holds_partial_coarse_first_pass_until_full_coverage_and_streams_1x_immediately() {
  let size = Size::new(16, 16);
  let image = Arc::new(SafeImage::new(size));
  let pose = ViewportPose::new(Point::new(-2.0, 2.0), 0.25);
  let mut state = FrameState::new();
  let mut cursor = FrameCursor::new();

  // Default passes start at step=64 (coarse): while any worker is still on pass 0, poll returns
  // None without draining dirty tiles; once all workers advance past pass 0, tiles flush intact.
  let fast_worker = Arc::new(TaskControl::new(500, 1, true));
  let slow_worker = Arc::new(TaskControl::new(1_000, 0, true));
  state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 1,
      passes: PassMask::DEFAULT,
      viewport_pose: pose,
    },
    [Arc::clone(&fast_worker), Arc::clone(&slow_worker)],
    Vec::new(),
  );
  let view = image.as_view();
  let batch = view.dirty_batch();
  view.set_pixel(Point::new(0, 0), Rgb::new(10, 20, 30), &batch);
  drop(batch);

  assert!(cursor.poll(&state, size).is_none());
  slow_worker.set_current_pass(1);
  let update = cursor.poll(&state, size).expect("coherent coarse frame after pass 0 completes");
  assert_eq!(update.completed_passes, 1);
  assert_eq!(update.tiles, [Rect::new(Point::new(0, 0), size)]);

  // Narrowest coarse pass (step=2, pass index 4) also holds until pass 4 finishes.
  let quarter_worker = Arc::new(TaskControl::new(500, 4, true));
  let quarter_passes = PassMask::try_new((1 << 4) | (1 << 5)).unwrap();
  state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 2,
      passes: quarter_passes,
      viewport_pose: pose,
    },
    [Arc::clone(&quarter_worker)],
    Vec::new(),
  );
  assert!(cursor.poll(&state, size).is_none());
  quarter_worker.set_current_pass(5);
  let quarter_update = cursor.poll(&state, size).expect("frame published after step=2 completes");
  assert_eq!(quarter_update.completed_passes, 1 << 4);

  // Single coarse pass only (step=64): publishes cleanly once render completes (idle).
  let coarse_only = PassMask::try_new(1 << 0).unwrap();
  let single_coarse_worker = Arc::new(TaskControl::new(100, 0, true));
  state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 3,
      passes: coarse_only,
      viewport_pose: pose,
    },
    [Arc::clone(&single_coarse_worker)],
    Vec::new(),
  );
  assert!(cursor.poll(&state, size).is_none());
  state.complete_task([], Rect::new(Point::new(0, 0), size));
  let idle_coarse = cursor.poll(&state, size).expect("completed single coarse pass publishes");
  assert_eq!(idle_coarse.completed_passes, 1 << 0);

  // Fine-only passes starting at 1x (step=1, pass index 5) bypass the coarse gate and stream live.
  let fine_worker = Arc::new(TaskControl::new(500, 5, true));
  let fine_only = PassMask::try_new(1 << 5).unwrap();
  state.start_render(
    RenderStart {
      image: Arc::clone(&image),
      acknowledged_seq: 4,
      passes: fine_only,
      viewport_pose: pose,
    },
    [Arc::clone(&fine_worker)],
    Vec::new(),
  );
  let fine_batch = view.dirty_batch();
  view.set_pixel(Point::new(1, 1), Rgb::new(40, 50, 60), &fine_batch);
  drop(fine_batch);
  let fine_update = cursor.poll(&state, size).expect("1x-only render streams immediately");
  assert_eq!(fine_update.completed_passes, 0);
  assert_eq!(fine_update.tiles, [Rect::new(Point::new(0, 0), size)]);
}
