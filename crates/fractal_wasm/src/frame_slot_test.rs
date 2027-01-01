#![forbid(unsafe_code)]

use std::sync::atomic::AtomicBool;
use std::thread;

use fractal_core::{DirtyTile, Point, Rect, Rgb, Size, ViewportPose};
use fractal_engine::render::{ActiveWorker, OverlayRect};
use fractal_state::frame_codec::{
  FRAME_PASS_PROGRESS_OFFSET_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  pack_tile_width_step,
  pack_worker_pass,
};

use super::*;

struct TelemetrySnapshot {
  workers: Vec<u32>,
  splits: Vec<u32>,
  completed: Vec<u32>,
}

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
    let header = &self.header.0[FRAME_POSE_OFFSET_WORDS..FRAME_PASS_PROGRESS_OFFSET_WORDS];
    ViewportPose {
      center: Point::new(read_f64_pair(&header[0..2]), read_f64_pair(&header[2..4])),
      scale_inv: read_f64_pair(&header[4..6]),
      rotation: read_f64_pair(&header[6..8]),
    }
  }

  #[must_use]
  pub(crate) fn tile_words(&self, tile_index: usize) -> [u32; TILE_HEADER_WORDS] {
    let base = tile_index * TILE_HEADER_WORDS;
    [
      self.tiles[base].load(Ordering::Relaxed),
      self.tiles[base + 1].load(Ordering::Relaxed),
      self.tiles[base + 2].load(Ordering::Relaxed),
      self.tiles[base + 3].load(Ordering::Relaxed),
    ]
  }

  pub(crate) fn with_pinned_image<R>(&self, visit: impl FnOnce(&SafeImage) -> R) -> Option<R> {
    let guard = self.buffers.lock().expect("slot buffers mutex not poisoned");
    guard.pinned_image.as_deref().map(visit)
  }

  #[cfg(not(miri))]
  #[must_use]
  fn telemetry_capacities(&self) -> (usize, usize, usize) {
    let guard = self.buffers.lock().expect("slot buffers mutex not poisoned");
    (guard.workers.capacity(), guard.splits.capacity(), guard.completed.capacity())
  }

  #[must_use]
  fn snapshot_telemetry(&self) -> TelemetrySnapshot {
    let worker_words = (self.header_word(8) as usize) * ACTIVE_WORKER_WORDS;
    let split_words = (self.header_word(9) as usize) * OVERLAY_RECT_WORDS;
    let completed_words = (self.header_word(10) as usize) * OVERLAY_RECT_WORDS;
    let guard = self.buffers.lock().expect("slot buffers mutex not poisoned");
    TelemetrySnapshot {
      workers: guard.workers[..worker_words].iter().map(|w| w.load(Ordering::Relaxed)).collect(),
      splits: guard.splits[..split_words].iter().map(|w| w.load(Ordering::Relaxed)).collect(),
      completed: guard.completed[..completed_words]
        .iter()
        .map(|w| w.load(Ordering::Relaxed))
        .collect(),
    }
  }
}

fn read_f64_pair(words: &[AtomicU32]) -> f64 {
  let low = u64::from(words[0].load(Ordering::Relaxed));
  let high = u64::from(words[1].load(Ordering::Relaxed));
  f64::from_bits(low | (high << 32))
}

fn sample_frame(image: Arc<SafeImage>, ack_seq: u32) -> FrameUpdate {
  let size = image.size();
  let top = Rect::new(Point::new(0, 0), Size::new(size.width, size.height / 2));
  let bottom = Rect::new(Point::new(0, size.height / 2), Size::new(size.width, size.height / 2));
  FrameUpdate {
    render_id: 3,
    acknowledged_seq: ack_seq,
    pass_index: 6,
    completed_passes: 0b0100_0000,
    enabled_passes: 0b1_0000_0111_1111,
    pass_progress: [255, 255, 255, 255, 255, 128, 255, 0, 0, 0, 0, 0, 77],
    viewport_pose: ViewportPose {
      center: Point::new(-0.5, 0.25),
      scale_inv: 0.0125,
      rotation: 0.5,
    },
    surface_epoch: 2,
    pan_x: -16,
    pan_y: 8,
    image,
    workers: vec![ActiveWorker {
      worker_id: 0,
      pass_index: 6,
      task_id: 7,
      bounds: top,
      cursor: Some(Point::new(1, 0)),
    }],
    splits: vec![OverlayRect::new(0, 6, top), OverlayRect::new(1, 6, bottom)],
    completed: vec![OverlayRect::new(0, 6, Rect::new(Point::new(0, 0), size))],
    tiles: vec![DirtyTile::new(Rect::new(Point::new(0, 0), size), 64)],
  }
}

#[test]
fn frame_slot_publishes_metadata_enforces_one_in_flight_ack_and_refunds_cancelled_credit() {
  let slot = SharedFrameSlot::new();
  let doorbell = FutexWord::new(0);
  assert!(!slot.control_ptr().is_null());
  assert!(!slot.header_ptr().is_null());
  assert_eq!((slot.header_ptr() as usize) % 8, 0);
  assert!(!slot.tiles_ptr().is_null());
  assert!(slot.can_publish_next_frame());

  let image = Arc::new(SafeImage::new(Size::new(4, 4)));
  let weak = Arc::downgrade(&image);
  {
    let view = image.as_view();
    let batch = view.dirty_batch(1);
    view.set_pixel(Point::new(0, 0), Rgb::new(10, 20, 30), &batch);
  }

  slot.publish(1, sample_frame(image, 9));
  assert!(!slot.can_publish_next_frame());
  assert_eq!(weak.strong_count(), 1);

  assert!(slot.try_acquire_read());
  assert!(!slot.try_acquire_read());
  assert_eq!(FRAME_SLOT_HEADER_WORDS, 32);
  assert_eq!(FRAME_SLOT_STRIDE_PIXELS_WORD, 28);
  assert_eq!(slot.header_word(0), 1);
  assert_eq!(slot.header_word(1), 3);
  assert_eq!(slot.header_word(2), 9);
  assert_eq!(slot.header_word(3), 6);
  assert_eq!(slot.header_word(6), 4);
  assert_eq!(slot.header_word(7), 4);
  assert_eq!(slot.header_word(8), 1);
  assert_eq!(slot.header_word(9), 2);
  assert_eq!(slot.header_word(10), 1);
  assert_eq!(slot.header_word(11), 1);
  assert_eq!(
    [slot.header_word(20), slot.header_word(21), slot.header_word(22), slot.header_word(23)],
    [
      u32::from_le_bytes([255, 255, 255, 255]),
      u32::from_le_bytes([255, 128, 255, 0]),
      u32::from_le_bytes([0, 0, 0, 0]),
      u32::from_le_bytes([77, 0, 0, 0]),
    ]
  );
  assert_eq!(slot.header_word(24), 2);
  assert_eq!(slot.header_word(25).cast_signed(), -16);
  assert_eq!(slot.header_word(26).cast_signed(), 8);
  assert_eq!(slot.header_word(28), 4);
  assert_eq!(
    slot.read_pose(),
    ViewportPose { center: Point::new(-0.5, 0.25), scale_inv: 0.0125, rotation: 0.5 }
  );
  assert_eq!(slot.tile_words(0), [0, 0, pack_tile_width_step(4, 64), 4]);
  let snapshot = slot.snapshot_telemetry();
  assert_eq!(snapshot.workers, vec![pack_worker_pass(0, 6), 7, 1, 0, 0, 0, 4, 2]);
  assert_eq!(
    snapshot.splits,
    vec![pack_worker_pass(0, 6), 0, 0, 4, 2, pack_worker_pass(1, 6), 0, 2, 4, 2]
  );
  assert_eq!(snapshot.completed, vec![pack_worker_pass(0, 6), 0, 0, 4, 4]);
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
}

#[test]
fn frame_slot_drain_before_reallocate_refunds_credit_and_reports_cancellation() {
  let slot = SharedFrameSlot::new();
  let doorbell = FutexWord::new(0);
  let image = Arc::new(SafeImage::new(Size::new(2, 2)));
  let weak = Arc::downgrade(&image);
  slot.publish(2, sample_frame(image, 10));
  assert!(!slot.can_publish_next_frame());
  assert!(slot.drain_before_reallocate(&doorbell));
  assert_eq!(weak.strong_count(), 0);
  assert!(slot.can_publish_next_frame());
  assert!(!slot.drain_before_reallocate(&doorbell));
}

#[test]
fn frame_slot_grows_uncapped_telemetry_bursts_without_truncation() {
  let slot = SharedFrameSlot::new();
  let doorbell = FutexWord::new(0);
  let image = Arc::new(SafeImage::new(Size::new(4, 4)));
  let burst_count = if cfg!(miri) { 32 } else { 700 };
  let splits: Vec<OverlayRect> = (0..burst_count)
    .map(|index| {
      let id = u32::try_from(index % 64).unwrap();
      OverlayRect::new(id, 4, Rect::new(Point::new(0, 0), Size::new(2, 2)))
    })
    .collect();
  let completed = splits.clone();

  slot.publish(
    1,
    FrameUpdate {
      render_id: 1,
      acknowledged_seq: 1,
      pass_index: 4,
      completed_passes: 0b1111,
      enabled_passes: 0b1_1111,
      pass_progress: [255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0],
      viewport_pose: ViewportPose { center: Point::new(0.0, 0.0), scale_inv: 1.0, rotation: 0.0 },
      surface_epoch: 1,
      pan_x: 0,
      pan_y: 0,
      image,
      workers: Vec::new(),
      splits,
      completed,
      tiles: Vec::new(),
    },
  );
  assert!(slot.try_acquire_read());
  assert_eq!(slot.header_word(9), u32::try_from(burst_count).unwrap());
  assert_eq!(slot.header_word(10), u32::try_from(burst_count).unwrap());
  let snapshot = slot.snapshot_telemetry();
  assert_eq!(snapshot.splits.len(), burst_count * OVERLAY_RECT_WORDS);
  assert_eq!(snapshot.completed.len(), burst_count * OVERLAY_RECT_WORDS);
  slot.release_read(&doorbell);
  slot.reclaim_pin_if_empty();
}

#[cfg(not(miri))]
#[test]
fn frame_slot_trims_oversized_telemetry_buffers_on_reclaim_and_reuses_cleanly() {
  let slot = SharedFrameSlot::new();
  let doorbell = FutexWord::new(0);
  // Exact threshold capacity (`2_048 * 8 = 16_384 == TELEMETRY_SHRINK_THRESHOLD_WORDS`) must be
  // retained without shrinking, while strictly exceeding the threshold trims back on reclaim.
  let exact_threshold_workers: Vec<ActiveWorker> = (0..(TELEMETRY_SHRINK_THRESHOLD_WORDS
    / ACTIVE_WORKER_WORDS))
    .map(|index| ActiveWorker {
      worker_id: u32::try_from(index % 64).unwrap(),
      pass_index: 5,
      task_id: u32::try_from(index + 1).unwrap(),
      bounds: Rect::new(Point::new(0, 0), Size::new(2, 2)),
      cursor: None,
    })
    .collect();
  let burst_count = 3_400;
  let splits: Vec<OverlayRect> = (0..burst_count)
    .map(|index| {
      let id = u32::try_from(index % 64).unwrap();
      OverlayRect::new(id, 4, Rect::new(Point::new(0, 0), Size::new(2, 2)))
    })
    .collect();
  let completed = splits.clone();

  slot.publish(
    1,
    FrameUpdate {
      render_id: 1,
      acknowledged_seq: 1,
      pass_index: 4,
      completed_passes: 0b1111,
      enabled_passes: 0b1_1111,
      pass_progress: [255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0],
      viewport_pose: ViewportPose { center: Point::new(0.0, 0.0), scale_inv: 1.0, rotation: 0.0 },
      surface_epoch: 1,
      pan_x: 0,
      pan_y: 0,
      image: Arc::new(SafeImage::new(Size::new(4, 4))),
      workers: exact_threshold_workers,
      splits,
      completed,
      tiles: Vec::new(),
    },
  );
  let (workers_cap, splits_cap, completed_cap) = slot.telemetry_capacities();
  assert_eq!(workers_cap, TELEMETRY_SHRINK_THRESHOLD_WORDS);
  assert!(splits_cap > TELEMETRY_SHRINK_THRESHOLD_WORDS);
  assert!(completed_cap > TELEMETRY_SHRINK_THRESHOLD_WORDS);
  assert!(slot.try_acquire_read());
  slot.release_read(&doorbell);
  slot.reclaim_pin_if_empty();

  let (retained_workers_cap, trimmed_splits_cap, trimmed_completed_cap) =
    slot.telemetry_capacities();
  assert_eq!(retained_workers_cap, TELEMETRY_SHRINK_THRESHOLD_WORDS);
  assert!(trimmed_splits_cap <= TELEMETRY_SHRINK_THRESHOLD_WORDS);
  assert!(trimmed_completed_cap <= TELEMETRY_SHRINK_THRESHOLD_WORDS);

  // Subsequent smaller frame reuses the trimmed buffers cleanly.
  let small_rect = OverlayRect::new(3, 5, Rect::new(Point::new(1, 1), Size::new(2, 2)));
  slot.publish(
    2,
    FrameUpdate {
      render_id: 2,
      acknowledged_seq: 2,
      pass_index: 5,
      completed_passes: 0b1_1111,
      enabled_passes: 0b11_1111,
      pass_progress: [255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0],
      viewport_pose: ViewportPose { center: Point::new(0.0, 0.0), scale_inv: 1.0, rotation: 0.0 },
      surface_epoch: 1,
      pan_x: 0,
      pan_y: 0,
      image: Arc::new(SafeImage::new(Size::new(4, 4))),
      workers: Vec::new(),
      splits: vec![small_rect],
      completed: vec![small_rect],
      tiles: Vec::new(),
    },
  );
  assert!(slot.try_acquire_read());
  let snapshot = slot.snapshot_telemetry();
  assert_eq!(snapshot.splits, encode_overlay_rect_words(&small_rect));
  assert_eq!(snapshot.completed, encode_overlay_rect_words(&small_rect));
  slot.release_read(&doorbell);
  slot.reclaim_pin_if_empty();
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
