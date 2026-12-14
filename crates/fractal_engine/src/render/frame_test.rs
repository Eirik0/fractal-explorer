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
fn frame_state_lifecycle_and_idle_deduplication() {
  let size = Size::new(16, 16);
  let image = Arc::new(SafeImage::new(size));
  let mut state = FrameState::new();
  let mut last_idle = None;

  assert!(state.snapshot(size, &mut last_idle).is_none());

  let left = Rect::new(Point::new(0, 0), Size::new(8, 16));
  let right = Rect::new(Point::new(8, 0), Size::new(8, 16));
  let split = SplitLine::between(left, right);
  let control = Arc::new(TaskControl::new(1_000, true));
  state.start_render(Arc::clone(&image), [Arc::clone(&control)], vec![split]);

  assert!(state.snapshot(Size::new(8, 8), &mut last_idle).is_none());

  let active = state.snapshot(size, &mut last_idle).unwrap();
  assert_eq!(active.render_id, 1);
  assert_eq!(active.splits, [split]);
  assert_eq!(active.completed, []);

  let cropped_strip = Rect::new(Point::new(0, 0), Size::new(8, 4));
  state.record_split([Arc::clone(&control)], None, [Some(cropped_strip), None, None, None]);
  let active_second = state.snapshot(size, &mut last_idle).unwrap();
  assert_eq!(active_second.splits, []);
  assert_eq!(active_second.completed, [cropped_strip]);

  state.complete_task([], right);
  let completed = state.snapshot(size, &mut last_idle).unwrap();
  assert_eq!(completed.render_id, 1);
  assert_eq!(completed.completed, [right]);
  assert!(state.snapshot(size, &mut last_idle).is_none());

  let mut reconnected_last_idle = None;
  let reconnected = state.snapshot(size, &mut reconnected_last_idle).unwrap();
  assert_eq!(reconnected.render_id, 1);
  assert_eq!(reconnected.completed, []);
  assert!(state.snapshot(size, &mut reconnected_last_idle).is_none());

  state.start_render(Arc::clone(&image), [Arc::clone(&control)], vec![split]);
  state.abort_render();
  assert!(state.snapshot(size, &mut reconnected_last_idle).is_none());
}
