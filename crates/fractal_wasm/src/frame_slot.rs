//! Lock-free 3-state shared-memory frame descriptor and `Arc<SafeImage>` reader-pinning slot for
//! zero-staging dirty-tile blits into `FramePresenter` (`1x` `4 B/px` Wasm pixel footprint).

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
use std::time::Duration;

use fractal_core::{SafeImage, ViewportPose};
use fractal_engine::render::FrameUpdate;
use fractal_state::frame_codec::{
  COMPLETED_WORDS,
  CURSOR_WORDS,
  FRAME_HEADER_WORDS,
  FRAME_POSE_OFFSET_WORDS,
  SPLIT_WORDS,
  TILE_HEADER_WORDS,
};

use crate::abi::{
  FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX,
  FRAME_SLOT_CONTROL_SENT_SEQ_INDEX,
  FRAME_SLOT_CONTROL_STATE_INDEX,
  FRAME_SLOT_CONTROL_WORDS,
  FRAME_SLOT_EMPTY,
  FRAME_SLOT_HEADER_WORDS,
  FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD,
  FRAME_SLOT_READING,
  FRAME_SLOT_READY,
  FRAME_SLOT_STRIDE_PIXELS_WORD,
};
use crate::futex::FutexWord;

#[cfg(not(miri))]
pub(crate) const MAX_FRAME_CURSORS: usize = 128;
#[cfg(miri)]
pub(crate) const MAX_FRAME_CURSORS: usize = 8;

#[cfg(not(miri))]
pub(crate) const MAX_FRAME_SPLITS: usize = 256;
#[cfg(miri)]
pub(crate) const MAX_FRAME_SPLITS: usize = 16;

#[cfg(not(miri))]
pub(crate) const MAX_FRAME_COMPLETED: usize = 512;
#[cfg(miri)]
pub(crate) const MAX_FRAME_COMPLETED: usize = 16;

// Covers 100% of possible 64x64 dirty tiles up to MAX_IMAGE_PIXELS (33,554_432) and
// MAX_IMAGE_DIMENSION (16,384) without truncation.
#[cfg(not(miri))]
pub(crate) const MAX_FRAME_TILES: usize = 8_512;
#[cfg(miri)]
pub(crate) const MAX_FRAME_TILES: usize = 64;

#[repr(C, align(8))]
#[derive(Debug)]
struct AlignedDescriptorHeader([AtomicU32; FRAME_SLOT_HEADER_WORDS]);

#[derive(Debug)]
pub(crate) struct SharedFrameSlot {
  control: [AtomicU32; FRAME_SLOT_CONTROL_WORDS],
  header: AlignedDescriptorHeader,
  cursors: Box<[AtomicU32]>,
  splits: Box<[AtomicU32]>,
  completed: Box<[AtomicU32]>,
  tiles: Box<[AtomicU32]>,
  pinned_image: Mutex<Option<Arc<SafeImage>>>,
}

impl SharedFrameSlot {
  #[must_use]
  pub(crate) fn new() -> Self {
    Self {
      control: std::array::from_fn(|_| AtomicU32::new(0)),
      header: AlignedDescriptorHeader(std::array::from_fn(|_| AtomicU32::new(0))),
      cursors: alloc_atomic_words(MAX_FRAME_CURSORS * CURSOR_WORDS),
      splits: alloc_atomic_words(MAX_FRAME_SPLITS * SPLIT_WORDS),
      completed: alloc_atomic_words(MAX_FRAME_COMPLETED * COMPLETED_WORDS),
      tiles: alloc_atomic_words(MAX_FRAME_TILES * TILE_HEADER_WORDS),
      pinned_image: Mutex::new(None),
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
  pub(crate) const fn cursors_ptr(&self) -> *const AtomicU32 {
    self.cursors.as_ptr()
  }

  #[must_use]
  pub(crate) const fn splits_ptr(&self) -> *const AtomicU32 {
    self.splits.as_ptr()
  }

  #[must_use]
  pub(crate) const fn completed_ptr(&self) -> *const AtomicU32 {
    self.completed.as_ptr()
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
      *self.pinned_image.lock().expect("pinned_image mutex not poisoned") = None;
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

    *self.pinned_image.lock().expect("pinned_image mutex not poisoned") = None;
  }

  /// Records the `rAF` `1`-in-flight frame acknowledgment and wakes the Coordinator doorbell.
  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  pub(crate) fn record_ack(&self, acked_seq: u32, doorbell: &FutexWord) {
    self.control[FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX].store(acked_seq, Ordering::Release);
    doorbell.bump_and_wake_one();
  }

  /// Publishes `frame` metadata and pins `frame.image` without copying pixel data.
  pub(crate) fn publish(&self, frame_seq: u32, frame: FrameUpdate) {
    assert!(frame.cursors.len() <= MAX_FRAME_CURSORS, "cursor count exceeds frame slot capacity");
    assert!(frame.tiles.len() <= MAX_FRAME_TILES, "dirty tile count exceeds frame slot capacity");

    let image_size = frame.image.size();
    #[cfg(target_arch = "wasm32")]
    let pixels_byte_offset = {
      let offset = u32::try_from(frame.image.as_atomic_slice().as_ptr() as usize)
        .expect("wasm32 pointer fits in u32");
      assert_ne!(offset, 0, "SafeImage pixel buffer offset must be non-null");
      offset
    };
    #[cfg(not(target_arch = "wasm32"))]
    let pixels_byte_offset = 0_u32;

    for (chunk, cursor) in self.cursors.as_chunks::<CURSOR_WORDS>().0.iter().zip(&frame.cursors) {
      chunk[0].store(cursor.x, Ordering::Relaxed);
      chunk[1].store(cursor.y, Ordering::Relaxed);
    }

    // Keep the most recent split/completed overlays if an extreme burst exceeds fixed slot bounds.
    let split_skip = frame.splits.len().saturating_sub(MAX_FRAME_SPLITS);
    let split_slice = &frame.splits[split_skip..];
    for (chunk, split) in self.splits.as_chunks::<SPLIT_WORDS>().0.iter().zip(split_slice) {
      chunk[0].store(split.start().x, Ordering::Relaxed);
      chunk[1].store(split.start().y, Ordering::Relaxed);
      chunk[2].store(split.end().x, Ordering::Relaxed);
      chunk[3].store(split.end().y, Ordering::Relaxed);
    }

    let completed_skip = frame.completed.len().saturating_sub(MAX_FRAME_COMPLETED);
    let completed_slice = &frame.completed[completed_skip..];
    for (chunk, rect) in self.completed.as_chunks::<COMPLETED_WORDS>().0.iter().zip(completed_slice)
    {
      chunk[0].store(rect.origin.x, Ordering::Relaxed);
      chunk[1].store(rect.origin.y, Ordering::Relaxed);
      chunk[2].store(rect.size.width, Ordering::Relaxed);
      chunk[3].store(rect.size.height, Ordering::Relaxed);
    }

    for (chunk, tile) in self.tiles.as_chunks::<TILE_HEADER_WORDS>().0.iter().zip(&frame.tiles) {
      chunk[0].store(tile.origin.x, Ordering::Relaxed);
      chunk[1].store(tile.origin.y, Ordering::Relaxed);
      chunk[2].store(tile.size.width, Ordering::Relaxed);
      chunk[3].store(tile.size.height, Ordering::Relaxed);
    }

    let cursor_count = u32::try_from(frame.cursors.len()).expect("cursor count fits in u32");
    let split_count = u32::try_from(split_slice.len()).expect("split count fits in u32");
    let completed_count =
      u32::try_from(completed_slice.len()).expect("completed count fits in u32");
    let tile_count = u32::try_from(frame.tiles.len()).expect("tile count fits in u32");

    let hdr = &self.header.0;
    hdr[0].store(frame_seq, Ordering::Relaxed);
    hdr[1].store(frame.render_id, Ordering::Relaxed);
    hdr[2].store(frame.acknowledged_seq, Ordering::Relaxed);
    hdr[3].store(frame.pass_index, Ordering::Relaxed);
    hdr[4].store(frame.completed_passes, Ordering::Relaxed);
    hdr[5].store(frame.enabled_passes, Ordering::Relaxed);
    hdr[6].store(image_size.width, Ordering::Relaxed);
    hdr[7].store(image_size.height, Ordering::Relaxed);
    hdr[8].store(cursor_count, Ordering::Relaxed);
    hdr[9].store(split_count, Ordering::Relaxed);
    hdr[10].store(completed_count, Ordering::Relaxed);
    hdr[11].store(tile_count, Ordering::Relaxed);
    write_pose_words(&hdr[FRAME_POSE_OFFSET_WORDS..FRAME_HEADER_WORDS], frame.viewport_pose);
    hdr[FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD].store(pixels_byte_offset, Ordering::Relaxed);
    hdr[FRAME_SLOT_STRIDE_PIXELS_WORD].store(image_size.width, Ordering::Relaxed);

    *self.pinned_image.lock().expect("pinned_image mutex not poisoned") = Some(frame.image);
    self.control[FRAME_SLOT_CONTROL_SENT_SEQ_INDEX].store(frame_seq, Ordering::Release);
    self.control[FRAME_SLOT_CONTROL_STATE_INDEX].store(FRAME_SLOT_READY, Ordering::Release);
  }
}

fn alloc_atomic_words(len: usize) -> Box<[AtomicU32]> {
  (0..len).map(|_| AtomicU32::new(0)).collect::<Vec<_>>().into_boxed_slice()
}

fn write_pose_words(words: &[AtomicU32], pose: ViewportPose) {
  write_f64_pair(&words[0..2], pose.origin.x);
  write_f64_pair(&words[2..4], pose.origin.y);
  write_f64_pair(&words[4..6], pose.scale_inv);
}

fn write_f64_pair(words: &[AtomicU32], val: f64) {
  let bits = val.to_bits();
  #[expect(clippy::cast_possible_truncation, reason = "extracting low 32 bits of IEEE-754 u64")]
  let lo = bits as u32;
  let hi = (bits >> 32) as u32;
  words[0].store(lo, Ordering::Relaxed);
  words[1].store(hi, Ordering::Relaxed);
}

#[cfg(test)]
#[path = "frame_slot_test.rs"]
mod tests;
