#![cfg_attr(not(test), warn(clippy::arithmetic_side_effects))]

use fractal_engine::render::FrameSnapshot;

use crate::wire::{COMPLETED_WORDS, CURSOR_WORDS, FRAME_HEADER_WORDS, SPLIT_WORDS};

/// Encodes a [`FrameSnapshot`] into a newly allocated little-endian `u32` word buffer.
#[must_use]
pub fn encode_frame(snapshot: &FrameSnapshot) -> Vec<u8> {
  let mut frame_data = Vec::new();
  encode_frame_into(snapshot, &mut frame_data);
  frame_data
}

/// Encodes a [`FrameSnapshot`] into `frame_data`, reusing existing buffer capacity:
/// `[render_id, width, height, cursor_count, split_count, completed_count, cursors..., splits...,
/// completed..., pixels...]`.
pub fn encode_frame_into(snapshot: &FrameSnapshot, frame_data: &mut Vec<u8>) {
  let size = snapshot.image.size();
  let cursor_count = u32::try_from(snapshot.cursors.len()).expect("cursor count fits in u32");
  let split_count = u32::try_from(snapshot.splits.len()).expect("split count fits in u32");
  let completed_count =
    u32::try_from(snapshot.completed.len()).expect("completed count fits in u32");
  let cursor_words =
    snapshot.cursors.len().checked_mul(CURSOR_WORDS).expect("cursor words fit in usize");
  let split_words =
    snapshot.splits.len().checked_mul(SPLIT_WORDS).expect("split words fit in usize");
  let completed_words =
    snapshot.completed.len().checked_mul(COMPLETED_WORDS).expect("completed words fit in usize");
  let total_words = FRAME_HEADER_WORDS
    .checked_add(cursor_words)
    .and_then(|words| words.checked_add(split_words))
    .and_then(|words| words.checked_add(completed_words))
    .and_then(|words| words.checked_add(snapshot.image.pixel_count()))
    .expect("frame word count fits in usize");
  let total_bytes = total_words.checked_mul(4).expect("frame byte length fits in usize");

  frame_data.clear();
  frame_data.resize(total_bytes, 0);
  let (chunks, _) = frame_data.as_chunks_mut::<4>();
  let mut writer = chunks.iter_mut();

  let mut write_u32 = |value: u32| {
    *writer.next().expect("frame buffer pre-sized for all words") = value.to_le_bytes();
  };

  write_u32(snapshot.render_id);
  write_u32(size.width);
  write_u32(size.height);
  write_u32(cursor_count);
  write_u32(split_count);
  write_u32(completed_count);

  for cursor in &snapshot.cursors {
    write_u32(cursor.x);
    write_u32(cursor.y);
  }

  for split in &snapshot.splits {
    write_u32(split.start().x);
    write_u32(split.start().y);
    write_u32(split.end().x);
    write_u32(split.end().y);
  }

  for rect in &snapshot.completed {
    write_u32(rect.origin.x);
    write_u32(rect.origin.y);
    write_u32(rect.size.width);
    write_u32(rect.size.height);
  }

  for (pixel, dst) in snapshot.image.pixels().zip(writer) {
    *dst = pixel.to_le_bytes();
  }
}

#[cfg(test)]
#[path = "frame_codec_test.rs"]
mod tests;
