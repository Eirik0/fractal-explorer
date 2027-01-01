#![cfg_attr(not(test), warn(clippy::arithmetic_side_effects))]

use std::error::Error;
use std::fmt;

use fractal_core::{DIRTY_TILE_SIZE, Rect, Size};
use fractal_engine::render::{ActiveWorker, FrameUpdate, OverlayRect, PASS_COUNT};

pub const FRAME_ACK_WORDS: usize = 1;
pub const PASS_PROGRESS_WORDS: usize = 4;
pub const FRAME_POSE_OFFSET_WORDS: usize = 12;
pub const FRAME_PASS_PROGRESS_OFFSET_WORDS: usize = 20;
pub const FRAME_SURFACE_EPOCH_WORD: usize = 24;
pub const FRAME_PAN_X_WORD: usize = 25;
pub const FRAME_PAN_Y_WORD: usize = 26;
pub const FRAME_HEADER_WORDS: usize = 27;
pub const ACTIVE_WORKER_WORDS: usize = 8;
pub const OVERLAY_RECT_WORDS: usize = 5;
pub const TILE_HEADER_WORDS: usize = 4;
pub const TILE_STEP_SHIFT: u32 = 29;
pub const TILE_WIDTH_MASK: u32 = 536_870_911;
pub const NO_CURSOR_COORD: u32 = 4_294_967_295;

const _: () = {
  assert!(FRAME_POSE_OFFSET_WORDS.is_multiple_of(2));
  assert!(FRAME_POSE_OFFSET_WORDS + 8 == FRAME_PASS_PROGRESS_OFFSET_WORDS);
  assert!(PASS_COUNT.div_ceil(4) == PASS_PROGRESS_WORDS);
  assert!(FRAME_PASS_PROGRESS_OFFSET_WORDS + PASS_PROGRESS_WORDS == FRAME_SURFACE_EPOCH_WORD);
  assert!(FRAME_SURFACE_EPOCH_WORD + 1 == FRAME_PAN_X_WORD);
  assert!(FRAME_PAN_X_WORD + 1 == FRAME_PAN_Y_WORD);
  assert!(FRAME_PAN_Y_WORD + 1 == FRAME_HEADER_WORDS);
  assert!(TILE_WIDTH_MASK == (1_u32 << TILE_STEP_SHIFT) - 1);
  assert!(NO_CURSOR_COORD == u32::MAX);
  assert!(
    PASS_COUNT.is_multiple_of(4)
      || (encode_pass_progress_words([u8::MAX; PASS_COUNT])[PASS_PROGRESS_WORDS - 1]
        >> ((PASS_COUNT % 4) * 8))
        == 0
  );
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameAckDecodeError {
  pub actual_len: usize,
}

impl fmt::Display for FrameAckDecodeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "expected {}-byte FrameAck payload, got {} bytes",
      FRAME_ACK_WORDS * 4,
      self.actual_len
    )
  }
}

impl Error for FrameAckDecodeError {}

/// Advances a cumulative `frame_seq` counter (`1..=u32::MAX`), wrapping `u32::MAX -> 1` so `0`
/// remains reserved as the uninitialized no-frame-sent sentinel across all hosts.
#[must_use]
pub const fn next_frame_seq(previous: u32) -> u32 {
  let next = previous.wrapping_add(1);
  if next == 0 { 1 } else { next }
}

/// Encodes a cumulative `frame_seq` acknowledgment as a 4-byte little-endian payload.
#[must_use]
pub const fn encode_frame_ack(frame_seq: u32) -> [u8; FRAME_ACK_WORDS * 4] {
  frame_seq.to_le_bytes()
}

/// Decodes a 4-byte little-endian cumulative `frame_seq` acknowledgment payload.
///
/// # Errors
///
/// Returns [`FrameAckDecodeError`] when `bytes.len() != 4`.
pub const fn decode_frame_ack(bytes: &[u8]) -> Result<u32, FrameAckDecodeError> {
  if let [b0, b1, b2, b3] = *bytes {
    Ok(u32::from_le_bytes([b0, b1, b2, b3]))
  } else {
    Err(FrameAckDecodeError { actual_len: bytes.len() })
  }
}

/// Encodes a [`FrameUpdate`] into a newly allocated little-endian binary frame buffer, streaming
/// dirty tile pixels directly from `frame.image` in a single copy without pre-zeroing:
/// - `u32[0..12]`: `[frame_seq, render_id, acknowledged_seq, pass_index, completed_passes,
///   enabled_passes, width, height, worker_count, split_count, completed_count, tile_count]`
/// - `f64[0..4]` (offset `48` B, 8-byte aligned): `[center_x, center_y, scale_inv, rotation]`
/// - `u32[20..24]` (offset `80` B): 13 packed `u8` per-pass sample-coverage bytes (`0..=255`) with
///   the 3 trailing unused padding bytes in word 3 guaranteed zero
/// - `u32[24..27]` (offset `96` B): `[surface_epoch, pan_x as u32, pan_y as u32]` (two's-complement
///   exact integer backing-pixel pan coordinates within `surface_epoch`)
/// - variable payload: `workers` (`8w`: `[packed_worker_pass, task_id, cursor_x, cursor_y,
///   bounds_x, bounds_y, bounds_w, bounds_h]`), `splits` (`5w`: `[packed_worker_pass, x, y, width,
///   height]`), `completed` (`5w`: `[packed_worker_pass, x, y, width, height]`), and `tiles` (`4w`
///   `[x, y, packed_width_step, height]` + `ceil(width / step) * ceil(height / step)` subsampled
///   row-major RGBA `u32` words).
#[must_use]
pub fn encode_frame(frame_seq: u32, frame: &FrameUpdate) -> Vec<u8> {
  let total_words = validate_and_measure_frame(frame);
  let total_bytes = total_words.checked_mul(4).expect("frame byte length fits in usize");
  let mut frame_data = Vec::with_capacity(total_bytes);

  for word in encode_frame_header_words(frame_seq, frame) {
    frame_data.extend_from_slice(&word.to_le_bytes());
  }
  for worker in &frame.workers {
    for word in encode_active_worker_words(worker) {
      frame_data.extend_from_slice(&word.to_le_bytes());
    }
  }
  for split in &frame.splits {
    for word in encode_overlay_rect_words(split) {
      frame_data.extend_from_slice(&word.to_le_bytes());
    }
  }
  for rect in &frame.completed {
    for word in encode_overlay_rect_words(rect) {
      frame_data.extend_from_slice(&word.to_le_bytes());
    }
  }

  append_dirty_tiles(frame, &mut frame_data);
  assert_eq!(frame_data.len(), total_bytes, "all pre-measured frame bytes must be populated");
  frame_data
}

/// Encodes the fixed 27-word binary frame header shared by WebSocket frames and the Wasm
/// `SharedFrameSlot`.
#[must_use]
pub fn encode_frame_header_words(frame_seq: u32, frame: &FrameUpdate) -> [u32; FRAME_HEADER_WORDS] {
  let size = frame.image.size();
  let worker_count = u32::try_from(frame.workers.len()).expect("worker count fits in u32");
  let split_count = u32::try_from(frame.splits.len()).expect("split count fits in u32");
  let completed_count = u32::try_from(frame.completed.len()).expect("completed count fits in u32");
  let tile_count = u32::try_from(frame.tiles.len()).expect("tile count fits in u32");
  let [real_low, real_high] = encode_f64_words(frame.viewport_pose.center.x);
  let [imaginary_low, imaginary_high] = encode_f64_words(frame.viewport_pose.center.y);
  let [scale_low, scale_high] = encode_f64_words(frame.viewport_pose.scale_inv);
  let [rotation_low, rotation_high] = encode_f64_words(frame.viewport_pose.rotation);
  let [progress_0, progress_1, progress_2, progress_3] =
    encode_pass_progress_words(frame.pass_progress);
  [
    frame_seq,
    frame.render_id,
    frame.acknowledged_seq,
    frame.pass_index,
    frame.completed_passes,
    frame.enabled_passes,
    size.width,
    size.height,
    worker_count,
    split_count,
    completed_count,
    tile_count,
    real_low,
    real_high,
    imaginary_low,
    imaginary_high,
    scale_low,
    scale_high,
    rotation_low,
    rotation_high,
    progress_0,
    progress_1,
    progress_2,
    progress_3,
    frame.surface_epoch,
    frame.pan_x.cast_unsigned(),
    frame.pan_y.cast_unsigned(),
  ]
}

/// Encodes an [`ActiveWorker`] into its fixed 8-word wire/shared-memory layout.
#[must_use]
pub const fn encode_active_worker_words(worker: &ActiveWorker) -> [u32; ACTIVE_WORKER_WORDS] {
  let (cursor_x, cursor_y) = match worker.cursor {
    Some(pt) => (pt.x, pt.y),
    None => (NO_CURSOR_COORD, NO_CURSOR_COORD),
  };
  [
    pack_worker_pass(worker.worker_id, worker.pass_index),
    worker.task_id,
    cursor_x,
    cursor_y,
    worker.bounds.origin.x,
    worker.bounds.origin.y,
    worker.bounds.size.width,
    worker.bounds.size.height,
  ]
}

/// Encodes an [`OverlayRect`] into its fixed 5-word wire/shared-memory layout.
#[must_use]
pub const fn encode_overlay_rect_words(rect: &OverlayRect) -> [u32; OVERLAY_RECT_WORDS] {
  [
    pack_worker_pass(rect.worker_id, rect.pass_index),
    rect.bounds.origin.x,
    rect.bounds.origin.y,
    rect.bounds.size.width,
    rect.bounds.size.height,
  ]
}

/// Packs `(worker_id, pass_index)` (`0..=u16::MAX` each) into one wire word:
/// low 16 bits = `worker_id`, high 16 bits = `pass_index`.
#[must_use]
pub const fn pack_worker_pass(worker_id: u32, pass_index: u32) -> u32 {
  assert_worker_pass_fits(worker_id, pass_index);
  let [w0, w1, _, _] = worker_id.to_le_bytes();
  let [p0, p1, _, _] = pass_index.to_le_bytes();
  u32::from_le_bytes([w0, w1, p0, p1])
}

/// Packs a dirty tile's width (`1..=TILE_WIDTH_MASK`) and 3-bit `log2(step)` code (`0..=6` for
/// `1..=64`; code `7` reserved) into tile header word 2 (`step == 1` leaves `width` unchanged).
#[must_use]
pub const fn pack_tile_width_step(width: u32, step: u8) -> u32 {
  assert!(width > 0 && width <= TILE_WIDTH_MASK, "tile width out of 29-bit wire range");
  width | (encode_tile_step_code(step) << TILE_STEP_SHIFT)
}

const fn encode_f64_words(value: f64) -> [u32; 2] {
  let bytes = value.to_le_bytes();
  [
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
    u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
  ]
}

const fn encode_pass_progress_words(progress: [u8; PASS_COUNT]) -> [u32; PASS_PROGRESS_WORDS] {
  [
    u32::from_le_bytes([progress[0], progress[1], progress[2], progress[3]]),
    u32::from_le_bytes([progress[4], progress[5], progress[6], progress[7]]),
    u32::from_le_bytes([progress[8], progress[9], progress[10], progress[11]]),
    u32::from_le_bytes([progress[12], 0, 0, 0]),
  ]
}

fn validate_and_measure_frame(frame: &FrameUpdate) -> usize {
  let size = frame.image.size();
  assert!(size.width > 0, "frame width must be non-zero");
  assert!(size.height > 0, "frame height must be non-zero");
  assert!(frame.viewport_pose.center.x.is_finite(), "frame center_x must be finite");
  assert!(frame.viewport_pose.center.y.is_finite(), "frame center_y must be finite");
  assert!(frame.viewport_pose.scale_inv.is_finite(), "frame scale_inv must be finite");
  assert!(frame.viewport_pose.scale_inv > 0.0, "frame scale_inv must be positive");
  assert!(frame.viewport_pose.rotation.is_finite(), "frame rotation must be finite");
  assert!(frame.surface_epoch > 0, "frame surface_epoch must be non-zero");
  assert_eq!(
    frame.completed_passes & !frame.enabled_passes,
    0,
    "completed_passes must be a subset of enabled_passes"
  );
  for (pass_index, &progress) in frame.pass_progress.iter().enumerate() {
    let bit = 1_u32 << pass_index;
    if (frame.enabled_passes & bit) == 0 {
      assert_eq!(progress, 0, "disabled pass must report zero pass_progress");
    }
    if (frame.completed_passes & bit) != 0 {
      assert_eq!(progress, u8::MAX, "completed pass must report full pass_progress");
    }
  }

  for worker in &frame.workers {
    assert_worker_pass_fits(worker.worker_id, worker.pass_index);
    assert_rect_within_frame(worker.bounds, size, "active worker bounds");
  }
  for split in &frame.splits {
    assert_worker_pass_fits(split.worker_id, split.pass_index);
    assert_rect_within_frame(split.bounds, size, "split rect");
  }
  for rect in &frame.completed {
    assert_worker_pass_fits(rect.worker_id, rect.pass_index);
    assert_rect_within_frame(rect.bounds, size, "completed rect");
  }

  let worker_words =
    frame.workers.len().checked_mul(ACTIVE_WORKER_WORDS).expect("worker words fit in usize");
  let split_words =
    frame.splits.len().checked_mul(OVERLAY_RECT_WORDS).expect("split words fit in usize");
  let completed_words =
    frame.completed.len().checked_mul(OVERLAY_RECT_WORDS).expect("completed words fit in usize");
  let mut tile_words = 0_usize;
  for &tile in &frame.tiles {
    assert_rect_within_frame(tile.rect, size, "dirty tile");
    let _ = encode_tile_step_code(tile.step);
    let step = u32::from(tile.step);
    let grid_w = tile.rect.size.width.div_ceil(step);
    let grid_h = tile.rect.size.height.div_ceil(step);
    let pixels = Size::new(grid_w, grid_h).area();
    let pixels = usize::try_from(pixels).expect("subsampled tile pixel count fits in usize");
    tile_words = tile_words
      .checked_add(TILE_HEADER_WORDS)
      .and_then(|words| words.checked_add(pixels))
      .expect("tile words fit in usize");
  }

  FRAME_HEADER_WORDS
    .checked_add(worker_words)
    .and_then(|words| words.checked_add(split_words))
    .and_then(|words| words.checked_add(completed_words))
    .and_then(|words| words.checked_add(tile_words))
    .expect("frame word count fits in usize")
}

fn append_dirty_tiles(frame: &FrameUpdate, frame_data: &mut Vec<u8>) {
  for &tile in &frame.tiles {
    frame_data.extend_from_slice(&tile.rect.origin.x.to_le_bytes());
    frame_data.extend_from_slice(&tile.rect.origin.y.to_le_bytes());
    frame_data
      .extend_from_slice(&pack_tile_width_step(tile.rect.size.width, tile.step).to_le_bytes());
    frame_data.extend_from_slice(&tile.rect.size.height.to_le_bytes());
    frame.image.append_rect_strided_le_bytes(tile.rect, tile.step, frame_data);
  }
}

const fn encode_tile_step_code(step: u8) -> u32 {
  assert!(step.is_power_of_two() && (step as u32) <= DIRTY_TILE_SIZE, "invalid dirty tile step");
  step.trailing_zeros()
}

const fn assert_worker_pass_fits(worker_id: u32, pass_index: u32) {
  assert!(worker_id <= u16::MAX as u32, "worker_id must fit in u16");
  assert!(pass_index <= u16::MAX as u32, "pass_index must fit in u16");
}

fn assert_rect_within_frame(rect: Rect<u32>, frame_size: Size<u32>, kind: &str) {
  assert!(rect.size.width > 0, "{kind} width must be non-zero");
  assert!(rect.size.height > 0, "{kind} height must be non-zero");
  assert!(
    rect.origin.x.checked_add(rect.size.width).is_some_and(|end_x| end_x <= frame_size.width),
    "{kind} exceeds frame width"
  );
  assert!(
    rect.origin.y.checked_add(rect.size.height).is_some_and(|end_y| end_y <= frame_size.height),
    "{kind} exceeds frame height"
  );
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<FrameAckDecodeError>();
};

#[cfg(test)]
#[path = "frame_codec_test.rs"]
mod tests;
