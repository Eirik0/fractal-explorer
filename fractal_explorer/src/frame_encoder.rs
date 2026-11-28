use std::sync::atomic::Ordering;

use crate::render::FrameSnapshot;

const FRAME_HEADER_WORDS: usize = 5;
const CURSOR_WORDS: usize = 2;
const SPLIT_WORDS: usize = 4;

/// Encodes a `FrameSnapshot` into a little-endian `u32` word stream:
/// `[render_id, width, height, cursor_count, split_count, cursors..., splits..., pixels...]`.
#[allow(clippy::cast_possible_truncation)]
pub fn encode_frame(snapshot: &FrameSnapshot) -> Vec<u8> {
  let buffer = snapshot.image.buffer();
  let size = snapshot.image.size();
  let total_words =
    FRAME_HEADER_WORDS + snapshot.cursors.len() * CURSOR_WORDS + snapshot.splits.len() * SPLIT_WORDS + buffer.len();

  let mut frame_data = vec![0u8; total_words * 4];
  let (chunks, _) = frame_data.as_chunks_mut::<4>();
  let mut writer = chunks.iter_mut();

  let mut write_u32 = |value: u32| {
    *writer.next().expect("frame buffer pre-sized for all words") = value.to_le_bytes();
  };

  write_u32(snapshot.render_id);
  write_u32(size.width);
  write_u32(size.height);
  write_u32(snapshot.cursors.len() as u32);
  write_u32(snapshot.splits.len() as u32);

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

  for (pixel, dst) in buffer.iter().zip(writer) {
    *dst = pixel.load(Ordering::Relaxed).to_le_bytes();
  }

  frame_data
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use super::*;
  use crate::cartesian_space::{Point, Rect, Size};
  use crate::palette::Rgb;
  use crate::render::SplitLine;
  use crate::safe_image::SafeImage;

  #[test]
  fn test_encode_frame_header_and_pixels() {
    let image = Arc::new(SafeImage::new(Size::new(2, 1)));
    let view = image.as_view();
    view.set_pixel(Point::new(0, 0), Rgb::new(10, 20, 30));
    view.set_pixel(Point::new(1, 0), Rgb::new(40, 50, 60));

    let split = SplitLine::between(Rect::new(Point::new(0, 0), Size::new(1, 1)), Rect::new(Point::new(1, 0), Size::new(1, 1)));
    let snapshot = FrameSnapshot { render_id: 7, image, cursors: vec![Point::new(1, 0)], splits: vec![split] };

    let bytes = encode_frame(&snapshot);
    let (chunks, remainder) = bytes.as_chunks::<4>();
    let expected_remainder: &[u8] = &[];
    assert_eq!(remainder, expected_remainder);
    let words: Vec<u32> = chunks.iter().copied().map(u32::from_le_bytes).collect();

    assert_eq!(words, vec![7, 2, 1, 1, 1, 1, 0, 1, 0, 1, 1, Rgb::new(10, 20, 30).to_u32(), Rgb::new(40, 50, 60).to_u32()]);
  }
}
