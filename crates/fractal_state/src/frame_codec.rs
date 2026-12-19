#![cfg_attr(not(test), warn(clippy::arithmetic_side_effects))]

use std::error::Error;
use std::fmt;

use fractal_engine::render::FrameUpdate;

pub const FRAME_ACK_WORDS: usize = 1;
pub const FRAME_HEADER_WORDS: usize = 18;
pub const FRAME_POSE_OFFSET_WORDS: usize = 12;
pub const CURSOR_WORDS: usize = 2;
pub const SPLIT_WORDS: usize = 4;
pub const COMPLETED_WORDS: usize = 4;
pub const TILE_HEADER_WORDS: usize = 4;

const _: () = {
  assert!(FRAME_POSE_OFFSET_WORDS.is_multiple_of(2));
  assert!(FRAME_POSE_OFFSET_WORDS + 6 == FRAME_HEADER_WORDS);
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
/// dirty tile pixels directly from `frame.image` in a single copy.
#[must_use]
pub fn encode_frame(frame_seq: u32, frame: &FrameUpdate) -> Vec<u8> {
  let mut frame_data = Vec::new();
  encode_frame_into(frame_seq, frame, &mut frame_data);
  frame_data
}

/// Encodes a [`FrameUpdate`] into `frame_data`, reusing existing buffer capacity and streaming
/// dirty tile pixels directly from `frame.image`:
/// - `u32[0..12]`: `[frame_seq, render_id, acknowledged_seq, pass_index, completed_passes,
///   enabled_passes, width, height, cursor_count, split_count, completed_count, tile_count]`
/// - `f64[0..3]` (offset `48` B, 8-byte aligned): `[origin_x, origin_y, scale_inv]`
/// - variable payload: `cursors (2w)`, `splits (4w)`, `completed (4w)`, and `tiles` (`4w` `[x, y,
///   width, height]` + `width * height` row-major RGBA `u32` words).
pub fn encode_frame_into(frame_seq: u32, frame: &FrameUpdate, frame_data: &mut Vec<u8>) {
  let total_words = validate_and_measure_frame(frame);
  let total_bytes = total_words.checked_mul(4).expect("frame byte length fits in usize");

  if frame_data.len() < total_bytes {
    frame_data.resize(total_bytes, 0);
  } else {
    frame_data.truncate(total_bytes);
  }
  let (chunks, _) = frame_data.as_chunks_mut::<4>();
  let mut writer = chunks.iter_mut();

  let mut write_u32 = |value: u32| {
    *writer.next().expect("frame buffer pre-sized for all words") = value.to_le_bytes();
  };

  let size = frame.image.size();
  let cursor_count = u32::try_from(frame.cursors.len()).expect("cursor count fits in u32");
  let split_count = u32::try_from(frame.splits.len()).expect("split count fits in u32");
  let completed_count = u32::try_from(frame.completed.len()).expect("completed count fits in u32");
  let tile_count = u32::try_from(frame.tiles.len()).expect("tile count fits in u32");

  write_u32(frame_seq);
  write_u32(frame.render_id);
  write_u32(frame.acknowledged_seq);
  write_u32(frame.pass_index);
  write_u32(frame.completed_passes);
  write_u32(frame.enabled_passes);
  write_u32(size.width);
  write_u32(size.height);
  write_u32(cursor_count);
  write_u32(split_count);
  write_u32(completed_count);
  write_u32(tile_count);

  for value in
    [frame.viewport_pose.origin.x, frame.viewport_pose.origin.y, frame.viewport_pose.scale_inv]
  {
    let bytes = value.to_le_bytes();
    write_u32(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
    write_u32(u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]));
  }

  for cursor in &frame.cursors {
    write_u32(cursor.x);
    write_u32(cursor.y);
  }
  for split in &frame.splits {
    write_u32(split.start().x);
    write_u32(split.start().y);
    write_u32(split.end().x);
    write_u32(split.end().y);
  }
  for rect in &frame.completed {
    write_u32(rect.origin.x);
    write_u32(rect.origin.y);
    write_u32(rect.size.width);
    write_u32(rect.size.height);
  }
  drop(write_u32);

  write_dirty_tiles(frame, writer.into_slice());
}

fn validate_and_measure_frame(frame: &FrameUpdate) -> usize {
  let size = frame.image.size();
  assert!(size.width > 0, "frame width must be non-zero");
  assert!(size.height > 0, "frame height must be non-zero");
  assert!(frame.viewport_pose.origin.x.is_finite(), "frame origin_x must be finite");
  assert!(frame.viewport_pose.origin.y.is_finite(), "frame origin_y must be finite");
  assert!(frame.viewport_pose.scale_inv.is_finite(), "frame scale_inv must be finite");
  assert!(frame.viewport_pose.scale_inv > 0.0, "frame scale_inv must be positive");
  assert_eq!(
    frame.completed_passes & !frame.enabled_passes,
    0,
    "completed_passes must be a subset of enabled_passes"
  );

  let cursor_words =
    frame.cursors.len().checked_mul(CURSOR_WORDS).expect("cursor words fit in usize");
  let split_words = frame.splits.len().checked_mul(SPLIT_WORDS).expect("split words fit in usize");
  let completed_words =
    frame.completed.len().checked_mul(COMPLETED_WORDS).expect("completed words fit in usize");
  let mut tile_words = 0_usize;
  for rect in &frame.tiles {
    assert!(rect.size.width > 0, "dirty tile width must be non-zero");
    assert!(rect.size.height > 0, "dirty tile height must be non-zero");
    assert!(
      rect.origin.x.checked_add(rect.size.width).is_some_and(|end_x| end_x <= size.width),
      "dirty tile exceeds frame width"
    );
    assert!(
      rect.origin.y.checked_add(rect.size.height).is_some_and(|end_y| end_y <= size.height),
      "dirty tile exceeds frame height"
    );
    let area = usize::try_from(rect.size.area()).expect("tile area fits in usize");
    tile_words = tile_words
      .checked_add(TILE_HEADER_WORDS)
      .and_then(|words| words.checked_add(area))
      .expect("tile words fit in usize");
  }

  FRAME_HEADER_WORDS
    .checked_add(cursor_words)
    .and_then(|words| words.checked_add(split_words))
    .and_then(|words| words.checked_add(completed_words))
    .and_then(|words| words.checked_add(tile_words))
    .expect("frame word count fits in usize")
}

fn write_dirty_tiles(frame: &FrameUpdate, mut out_words: &mut [[u8; 4]]) {
  for &rect in &frame.tiles {
    let (header_words, after_header) = out_words.split_at_mut(TILE_HEADER_WORDS);
    header_words[0] = rect.origin.x.to_le_bytes();
    header_words[1] = rect.origin.y.to_le_bytes();
    header_words[2] = rect.size.width.to_le_bytes();
    header_words[3] = rect.size.height.to_le_bytes();

    let area = usize::try_from(rect.size.area()).expect("tile area fits in usize");
    let (dst_pixels, rest) = after_header.split_at_mut(area);
    frame.image.copy_rect_le_bytes(rect, dst_pixels);
    out_words = rest;
  }
  assert!(out_words.is_empty(), "all pre-sized frame words must be populated");
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<FrameAckDecodeError>();
};

#[cfg(test)]
#[path = "frame_codec_test.rs"]
mod tests;
