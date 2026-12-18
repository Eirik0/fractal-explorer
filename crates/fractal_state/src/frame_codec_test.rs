use std::sync::Arc;

use fractal_core::{Point, Rect, Rgb, SafeImage, Size};
use fractal_engine::render::{FrameSnapshot, SplitLine};

use super::*;

#[test]
fn encode_frame_header_and_pixels() {
  let image = Arc::new(SafeImage::new(Size::new(2, 1)));
  let view = image.as_view();
  let batch = view.dirty_batch();
  view.set_pixel(Point::new(0, 0), Rgb::new(10, 20, 30), &batch);
  view.set_pixel(Point::new(1, 0), Rgb::new(40, 50, 60), &batch);

  let split = SplitLine::between(
    Rect::new(Point::new(0, 0), Size::new(1, 1)),
    Rect::new(Point::new(1, 0), Size::new(1, 1)),
  );
  let completed_rect = Rect::new(Point::new(0, 0), Size::new(1, 1));
  let snapshot = FrameSnapshot {
    render_id: 7,
    image,
    cursors: vec![Point::new(1, 0)],
    splits: vec![split],
    completed: vec![completed_rect],
  };

  let bytes = encode_frame(&snapshot);
  let (chunks, remainder) = bytes.as_chunks::<4>();
  assert_eq!(remainder, [0u8; 0]);
  let words: Vec<u32> = chunks.iter().copied().map(u32::from_le_bytes).collect();

  assert_eq!(
    words,
    [
      7,
      2,
      1,
      1,
      1,
      1,
      1,
      0,
      1,
      0,
      1,
      1,
      0,
      0,
      1,
      1,
      Rgb::new(10, 20, 30).to_u32(),
      Rgb::new(40, 50, 60).to_u32()
    ]
  );
}
