//! Lock-free 3-state shared-memory frame descriptor and `Arc<SafeImage>` reader-pinning slot for
//! zero-staging dirty-tile blits and uncapped growable overlay telemetry into `FramePresenter`.

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
use std::time::Duration;

use fractal_core::{SafeImage, ViewportPose};
use fractal_engine::render::{ActiveWorker, FrameUpdate, OverlayRect};
use fractal_state::frame_codec::{
  ACTIVE_WORKER_WORDS,
  FRAME_HEADER_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  OVERLAY_RECT_WORDS,
  TILE_HEADER_WORDS,
  encode_active_worker_words,
  encode_overlay_rect_words,
};

use crate::abi::{
  FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD,
  FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
  FRAME_SLOT_CONTROL_SENT_SEQ_INDEX,
  FRAME_SLOT_CONTROL_STATE_INDEX,
  FRAME_SLOT_CONTROL_WORDS,
  FRAME_SLOT_EMPTY,
  FRAME_SLOT_HEADER_WORDS,
  FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD,
  FRAME_SLOT_READING,
  FRAME_SLOT_READY,
  FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD,
  FRAME_SLOT_STRIDE_PIXELS_WORD,
  FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD,
};
use crate::futex::FutexWord;

// Covers 100% of possible 64x64 dirty tiles up to MAX_IMAGE_PIXELS (33,554,432) and
// MAX_IMAGE_DIMENSION (16,384) without truncation.
#[cfg(not(miri))]
pub(crate) const MAX_FRAME_TILES: usize = 8_512;
#[cfg(miri)]
pub(crate) const MAX_FRAME_TILES: usize = 64;

const TELEMETRY_SHRINK_THRESHOLD_WORDS: usize = 16_384;
const TELEMETRY_RETAIN_WORDS: usize = 4_096;

#[repr(C, align(8))]
#[derive(Debug)]
struct AlignedDescriptorHeader([AtomicU32; FRAME_SLOT_HEADER_WORDS]);

#[derive(Debug, Default)]
struct SlotBuffers {
  pinned_image: Option<Arc<SafeImage>>,
  workers: Vec<AtomicU32>,
  splits: Vec<AtomicU32>,
  completed: Vec<AtomicU32>,
}

impl SlotBuffers {
  fn release_pinned_and_trim(&mut self) {
    self.pinned_image = None;
    trim_oversized_buffer(&mut self.workers);
    trim_oversized_buffer(&mut self.splits);
    trim_oversized_buffer(&mut self.completed);
  }
}

#[derive(Debug)]
pub(crate) struct SharedFrameSlot {
  control: [AtomicU32; FRAME_SLOT_CONTROL_WORDS],
  header: AlignedDescriptorHeader,
  tiles: Box<[AtomicU32]>,
  buffers: Mutex<SlotBuffers>,
}

impl SharedFrameSlot {
  #[must_use]
  pub(crate) fn new() -> Self {
    let tiles_len =
      MAX_FRAME_TILES.checked_mul(TILE_HEADER_WORDS).expect("tile arena length fits in usize");
    Self {
      control: std::array::from_fn(|_| AtomicU32::new(0)),
      header: AlignedDescriptorHeader(std::array::from_fn(|_| AtomicU32::new(0))),
      tiles: alloc_atomic_words(tiles_len),
      buffers: Mutex::new(SlotBuffers::default()),
    }
  }

  #[must_use]
  pub(crate) const fn control_ptr(&self) -> *const AtomicU32 {
    self.control.as_ptr()
  }

  #[must_use]
  pub(crate) const fn header_ptr(&self) -> *const AtomicU32 {
    self.header.0.as_ptr()
  }

  #[must_use]
  pub(crate) const fn tiles_ptr(&self) -> *const AtomicU32 {
    self.tiles.as_ptr()
  }

  /// Returns `true` when no unread frame is buffered and the previous `rAF` `1`-in-flight credit
  /// has been acknowledged by `FramePresenter`.
  #[must_use]
  pub(crate) fn can_publish_next_frame(&self) -> bool {
    if self.control[FRAME_SLOT_CONTROL_STATE_INDEX].load(Ordering::Acquire) != FRAME_SLOT_EMPTY {
      return false;
    }
    let sent = self.control[FRAME_SLOT_CONTROL_SENT_SEQ_INDEX].load(Ordering::Acquire);
    sent == 0 || self.control[FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX].load(Ordering::Acquire) == sent
  }

  /// Releases any pinned `Arc<SafeImage>` once the Presenter finishes its synchronous dirty-tile
  /// copy and transitions `FRAME_SLOT_CONTROL_STATE_INDEX` back to `FRAME_SLOT_EMPTY`.
  pub(crate) fn reclaim_pin_if_empty(&self) {
    if self.control[FRAME_SLOT_CONTROL_STATE_INDEX].load(Ordering::Acquire) == FRAME_SLOT_EMPTY {
      self.buffers.lock().expect("slot buffers mutex not poisoned").release_pinned_and_trim();
    }
  }

  /// Cancels any unconsumed `FRAME_SLOT_READY` frame (refunding its unconsumed `1`-in-flight
  /// credit), waits for any in-progress synchronous `FRAME_SLOT_READING` blit (`< 1 ms`) to finish,
  /// and drops the pinned `Arc<SafeImage>` so `ViewportState::acquire_writable_image` never
  /// observes reader contention or `2x` resize memory overlap.
  pub(crate) fn drain_before_reallocate(&self, doorbell: &FutexWord) {
    if self.control[FRAME_SLOT_CONTROL_STATE_INDEX]
      .compare_exchange(FRAME_SLOT_READY, FRAME_SLOT_EMPTY, Ordering::AcqRel, Ordering::Acquire)
      .is_ok()
    {
      let sent = self.control[FRAME_SLOT_CONTROL_SENT_SEQ_INDEX].load(Ordering::Relaxed);
      self.control[FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX].store(sent, Ordering::Release);
    }

    #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
    while self.control[FRAME_SLOT_CONTROL_STATE_INDEX].load(Ordering::Acquire) == FRAME_SLOT_READING
    {
      let observed = doorbell.load();
      if self.control[FRAME_SLOT_CONTROL_STATE_INDEX].load(Ordering::Acquire) != FRAME_SLOT_READING
      {
        break;
      }
      doorbell.wait(observed, Some(Duration::from_millis(1)));
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    {
      let _ = doorbell;
      assert_ne!(
        self.control[FRAME_SLOT_CONTROL_STATE_INDEX].load(Ordering::Acquire),
        FRAME_SLOT_READING,
        "single-threaded Presenter cannot hold FRAME_SLOT_READING during Wasm execution"
      );
    }

    self.buffers.lock().expect("slot buffers mutex not poisoned").release_pinned_and_trim();
  }

  /// Records the `rAF` `1`-in-flight frame acknowledgment and wakes the Coordinator doorbell.
  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  pub(crate) fn record_ack(&self, acked_seq: u32, doorbell: &FutexWord) {
    self.control[FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX].store(acked_seq, Ordering::Release);
    doorbell.bump_and_wake_one();
  }

  /// Publishes `frame` metadata and pins `frame.image` plus uncapped reusable telemetry buffers
  /// without copying pixel data.
  pub(crate) fn publish(&self, frame_seq: u32, frame: FrameUpdate) {
    assert!(frame.tiles.len() <= MAX_FRAME_TILES, "dirty tile count exceeds frame slot capacity");

    let image_size = frame.image.size();
    let pixels_byte_offset = linear_slice_byte_offset(frame.image.as_atomic_slice());

    for (chunk, tile) in self.tiles.as_chunks::<TILE_HEADER_WORDS>().0.iter().zip(&frame.tiles) {
      chunk[0].store(tile.origin.x, Ordering::Relaxed);
      chunk[1].store(tile.origin.y, Ordering::Relaxed);
      chunk[2].store(tile.size.width, Ordering::Relaxed);
      chunk[3].store(tile.size.height, Ordering::Relaxed);
    }

    let worker_count = u32::try_from(frame.workers.len()).expect("worker count fits in u32");
    let split_count = u32::try_from(frame.splits.len()).expect("split count fits in u32");
    let completed_count =
      u32::try_from(frame.completed.len()).expect("completed count fits in u32");
    let tile_count = u32::try_from(frame.tiles.len()).expect("tile count fits in u32");

    let (workers_byte_offset, splits_byte_offset, completed_byte_offset) = {
      let mut buffers = self.buffers.lock().expect("slot buffers mutex not poisoned");
      let workers_offset = write_active_workers(&mut buffers.workers, &frame.workers);
      let splits_offset = write_overlay_rects(&mut buffers.splits, &frame.splits);
      let completed_offset = write_overlay_rects(&mut buffers.completed, &frame.completed);
      buffers.pinned_image = Some(frame.image);
      drop(buffers);
      (workers_offset, splits_offset, completed_offset)
    };

    let header = &self.header.0;
    header[0].store(frame_seq, Ordering::Relaxed);
    header[1].store(frame.render_id, Ordering::Relaxed);
    header[2].store(frame.acknowledged_seq, Ordering::Relaxed);
    header[3].store(frame.pass_index, Ordering::Relaxed);
    header[4].store(frame.completed_passes, Ordering::Relaxed);
    header[5].store(frame.enabled_passes, Ordering::Relaxed);
    header[6].store(image_size.width, Ordering::Relaxed);
    header[7].store(image_size.height, Ordering::Relaxed);
    header[8].store(worker_count, Ordering::Relaxed);
    header[9].store(split_count, Ordering::Relaxed);
    header[10].store(completed_count, Ordering::Relaxed);
    header[11].store(tile_count, Ordering::Relaxed);
    write_pose_words(&header[FRAME_POSE_OFFSET_WORDS..FRAME_HEADER_WORDS], frame.viewport_pose);
    header[FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD].store(pixels_byte_offset, Ordering::Relaxed);
    header[FRAME_SLOT_STRIDE_PIXELS_WORD].store(image_size.width, Ordering::Relaxed);
    header[FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD].store(workers_byte_offset, Ordering::Relaxed);
    header[FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD].store(splits_byte_offset, Ordering::Relaxed);
    header[FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD].store(completed_byte_offset, Ordering::Relaxed);

    self.control[FRAME_SLOT_CONTROL_SENT_SEQ_INDEX].store(frame_seq, Ordering::Release);
    self.control[FRAME_SLOT_CONTROL_STATE_INDEX].store(FRAME_SLOT_READY, Ordering::Release);
  }
}

fn write_active_workers(destination: &mut Vec<AtomicU32>, workers: &[ActiveWorker]) -> u32 {
  if workers.is_empty() {
    return 0;
  }
  let needed =
    workers.len().checked_mul(ACTIVE_WORKER_WORDS).expect("active worker words fit in usize");
  ensure_atomic_len(destination, needed);
  for (chunk, worker) in
    destination[..needed].as_chunks::<ACTIVE_WORKER_WORDS>().0.iter().zip(workers)
  {
    for (slot, word) in chunk.iter().zip(encode_active_worker_words(worker)) {
      slot.store(word, Ordering::Relaxed);
    }
  }
  linear_slice_byte_offset(&destination[..needed])
}

fn write_overlay_rects(destination: &mut Vec<AtomicU32>, rects: &[OverlayRect]) -> u32 {
  if rects.is_empty() {
    return 0;
  }
  let needed =
    rects.len().checked_mul(OVERLAY_RECT_WORDS).expect("overlay rect words fit in usize");
  ensure_atomic_len(destination, needed);
  for (chunk, rect) in destination[..needed].as_chunks::<OVERLAY_RECT_WORDS>().0.iter().zip(rects) {
    for (slot, word) in chunk.iter().zip(encode_overlay_rect_words(rect)) {
      slot.store(word, Ordering::Relaxed);
    }
  }
  linear_slice_byte_offset(&destination[..needed])
}

fn ensure_atomic_len(buffer: &mut Vec<AtomicU32>, needed: usize) {
  buffer.resize_with(buffer.len().max(needed), || AtomicU32::new(0));
}

fn trim_oversized_buffer(buffer: &mut Vec<AtomicU32>) {
  if buffer.capacity() > TELEMETRY_SHRINK_THRESHOLD_WORDS {
    buffer.truncate(TELEMETRY_RETAIN_WORDS);
    buffer.shrink_to(TELEMETRY_RETAIN_WORDS);
  }
}

#[cfg_attr(
  not(target_arch = "wasm32"),
  expect(
    clippy::missing_const_for_fn,
    reason = "wasm32 branch computes a runtime linear-memory slice pointer"
  )
)]
fn linear_slice_byte_offset(slice: &[AtomicU32]) -> u32 {
  #[cfg(target_arch = "wasm32")]
  {
    let offset = u32::try_from(slice.as_ptr() as usize).expect("wasm32 pointer fits in u32");
    assert_ne!(offset, 0, "linear-memory slice offset must be non-null");
    offset
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    let _ = slice;
    0_u32
  }
}

fn alloc_atomic_words(len: usize) -> Box<[AtomicU32]> {
  (0..len).map(|_| AtomicU32::new(0)).collect::<Vec<_>>().into_boxed_slice()
}

fn write_pose_words(words: &[AtomicU32], pose: ViewportPose) {
  write_f64_pair(&words[0..2], pose.center.x);
  write_f64_pair(&words[2..4], pose.center.y);
  write_f64_pair(&words[4..6], pose.scale_inv);
  write_f64_pair(&words[6..8], pose.rotation);
}

fn write_f64_pair(words: &[AtomicU32], value: f64) {
  let bits = value.to_bits();
  #[expect(clippy::cast_possible_truncation, reason = "extracting low 32 bits of IEEE-754 u64")]
  let low = bits as u32;
  let high = (bits >> 32) as u32;
  words[0].store(low, Ordering::Relaxed);
  words[1].store(high, Ordering::Relaxed);
}

#[cfg(test)]
#[path = "frame_slot_test.rs"]
mod tests;
