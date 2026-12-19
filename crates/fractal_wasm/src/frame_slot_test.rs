#![forbid(unsafe_code)]

use std::sync::atomic::AtomicBool;
use std::thread;

use fractal_core::{Point, Rect, Rgb, Size};
use fractal_engine::render::SplitLine;

use super::*;

impl SharedFrameSlot {
  /// Transitions `FRAME_SLOT_READY -> FRAME_SLOT_READING` (matching TypeScript
  /// `Atomics.compareExchange`).
  pub(crate) fn try_acquire_read(&self) -> bool {
    self.control[FRAME_SLOT_CONTROL_STATE_INDEX]
      .compare_exchange(FRAME_SLOT_READY, FRAME_SLOT_READING, Ordering::Acquire, Ordering::Relaxed)
      .is_ok()
  }

  /// Transitions `FRAME_SLOT_READING -> FRAME_SLOT_EMPTY` and wakes the Coordinator doorbell.
  pub(crate) fn release_read(&self, doorbell: &FutexWord) {
    self.control[FRAME_SLOT_CONTROL_STATE_INDEX].store(FRAME_SLOT_EMPTY, Ordering::Release);
    doorbell.bump_and_wake_one();
  }

  #[must_use]
  pub(crate) fn header_word(&self, index: usize) -> u32 {
    self.header.0[index].load(Ordering::Relaxed)
  }

  #[must_use]
  pub(crate) fn read_pose(&self) -> ViewportPose {
    let hdr = &self.header.0[FRAME_POSE_OFFSET_WORDS..FRAME_HEADER_WORDS];
    ViewportPose {
      origin: Point::new(read_f64_pair(&hdr[0..2]), read_f64_pair(&hdr[2..4])),
      scale_inv: read_f64_pair(&hdr[4..6]),
    }
  }

  #[must_use]
  pub(crate) fn tile_rect(&self, tile_index: usize) -> Rect<u32> {
    let base = tile_index * TILE_HEADER_WORDS;
    Rect::new(
      Point::new(
        self.tiles[base].load(Ordering::Relaxed),
        self.tiles[base + 1].load(Ordering::Relaxed),
      ),
      Size::new(
        self.tiles[base + 2].load(Ordering::Relaxed),
        self.tiles[base + 3].load(Ordering::Relaxed),
      ),
    )
  }

  pub(crate) fn with_pinned_image<R>(&self, visit: impl FnOnce(&SafeImage) -> R) -> Option<R> {
    let guard = self.pinned_image.lock().expect("pinned_image mutex not poisoned");
    guard.as_deref().map(visit)
  }
}

fn read_f64_pair(words: &[AtomicU32]) -> f64 {
  let lo = u64::from(words[0].load(Ordering::Relaxed));
  let hi = u64::from(words[1].load(Ordering::Relaxed));
  f64::from_bits(lo | (hi << 32))
}

fn sample_frame(image: Arc<SafeImage>, ack_seq: u32) -> FrameUpdate {
  let size = image.size();
  FrameUpdate {
    render_id: 3,
    acknowledged_seq: ack_seq,
    pass_index: 5,
    completed_passes: 0b0010_0000,
    enabled_passes: 0b0011_1111,
    viewport_pose: ViewportPose { origin: Point::new(-2.0, 1.5), scale_inv: 0.0125 },
    image,
    cursors: vec![Point::new(1, 2)],
    splits: vec![SplitLine::between(
      Rect::new(Point::new(0, 0), Size::new(4, 2)),
      Rect::new(Point::new(0, 2), Size::new(4, 2)),
    )],
    completed: vec![Rect::new(Point::new(0, 0), size)],
    tiles: vec![Rect::new(Point::new(0, 0), size)],
  }
}

#[test]
fn frame_slot_publishes_metadata_enforces_one_in_flight_ack_and_refunds_cancelled_credit() {
  let slot = SharedFrameSlot::new();
  let doorbell = FutexWord::new(0);
  assert!(!slot.control_ptr().is_null());
  assert!(!slot.header_ptr().is_null());
  assert_eq!((slot.header_ptr() as usize) % 8, 0);
  assert!(!slot.cursors_ptr().is_null());
  assert!(!slot.splits_ptr().is_null());
  assert!(!slot.completed_ptr().is_null());
  assert!(!slot.tiles_ptr().is_null());
  assert!(slot.can_publish_next_frame());

  let image = Arc::new(SafeImage::new(Size::new(4, 4)));
  let weak = Arc::downgrade(&image);
  {
    let view = image.as_view();
    let batch = view.dirty_batch();
    view.set_pixel(Point::new(0, 0), Rgb::new(10, 20, 30), &batch);
  }

  slot.publish(1, sample_frame(image, 9));
  assert!(!slot.can_publish_next_frame());
  assert_eq!(weak.strong_count(), 1);

  assert!(slot.try_acquire_read());
  assert!(!slot.try_acquire_read());
  assert_eq!(FRAME_SLOT_HEADER_WORDS, 20);
  assert_eq!(FRAME_SLOT_STRIDE_PIXELS_WORD, 19);
  assert_eq!(slot.header_word(0), 1);
  assert_eq!(slot.header_word(1), 3);
  assert_eq!(slot.header_word(2), 9);
  assert_eq!(slot.header_word(3), 5);
  assert_eq!(slot.header_word(6), 4);
  assert_eq!(slot.header_word(7), 4);
  assert_eq!(slot.header_word(11), 1);
  assert_eq!(slot.header_word(19), 4);
  assert_eq!(slot.read_pose(), ViewportPose { origin: Point::new(-2.0, 1.5), scale_inv: 0.0125 });
  assert_eq!(slot.tile_rect(0), Rect::new(Point::new(0, 0), Size::new(4, 4)));
  let first_pixel =
    slot.with_pinned_image(|pinned| pinned.as_atomic_slice()[0].load(Ordering::Relaxed)).unwrap();
  assert_eq!(first_pixel, Rgb::new(10, 20, 30).to_u32());

  // Releasing read unpins Arc<SafeImage> on reclaim, while 1-in-flight pacing stays gated until rAF
  // ack.
  slot.release_read(&doorbell);
  slot.reclaim_pin_if_empty();
  assert_eq!(weak.strong_count(), 0);
  assert!(!slot.can_publish_next_frame());

  slot.record_ack(1, &doorbell);
  assert!(slot.can_publish_next_frame());

  // Cancelling an unread FRAME_SLOT_READY frame before resize refunds the 1-in-flight ack credit so
  // subsequent frames never deadlock.
  let second_image = Arc::new(SafeImage::new(Size::new(2, 2)));
  let second_weak = Arc::downgrade(&second_image);
  slot.publish(2, sample_frame(second_image, 10));
  assert!(!slot.can_publish_next_frame());
  slot.drain_before_reallocate(&doorbell);
  assert_eq!(second_weak.strong_count(), 0);
  assert!(slot.can_publish_next_frame());
}

#[test]
fn drain_before_reallocate_waits_for_active_reader_before_unpinning_image() {
  let slot = SharedFrameSlot::new();
  let doorbell = FutexWord::new(0);
  let pause_clock = FutexWord::new(0);
  let image = Arc::new(SafeImage::new(Size::new(4, 4)));
  let weak = Arc::downgrade(&image);
  slot.publish(1, sample_frame(image, 1));

  let reader_acquired = AtomicBool::new(false);
  let drainer_entered = AtomicBool::new(false);

  thread::scope(|scope| {
    let reader = scope.spawn(|| {
      assert!(slot.try_acquire_read());
      reader_acquired.store(true, Ordering::Release);
      while !drainer_entered.load(Ordering::Acquire) {
        thread::yield_now();
      }
      #[cfg(not(miri))]
      pause_clock.wait(0, Some(Duration::from_millis(5)));
      #[cfg(miri)]
      for _ in 0..16 {
        thread::yield_now();
      }
      let _ = &pause_clock;
      assert_eq!(weak.strong_count(), 1);
      slot.release_read(&doorbell);
    });

    let drainer = scope.spawn(|| {
      while !reader_acquired.load(Ordering::Acquire) {
        thread::yield_now();
      }
      drainer_entered.store(true, Ordering::Release);
      slot.drain_before_reallocate(&doorbell);
    });

    reader.join().unwrap();
    drainer.join().unwrap();
    assert_eq!(weak.strong_count(), 0);
  });
}
