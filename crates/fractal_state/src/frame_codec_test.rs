use std::sync::Arc;

use fractal_core::{Point, Rect, Rgb, SafeImage, Size, ViewportPose};
use fractal_engine::render::{FrameUpdate, SplitLine};
use serde::Deserialize;

use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenPose {
  origin_x: f64,
  origin_y: f64,
  scale_inv: f64,
}

#[derive(Debug, Deserialize)]
struct GoldenTile {
  x: u32,
  y: u32,
  width: u32,
  height: u32,
  pixels: Vec<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenBinaryFrame {
  name: String,
  frame_seq: u32,
  render_id: u32,
  acknowledged_seq: u32,
  pass_index: u32,
  completed_passes: u32,
  enabled_passes: u32,
  width: u32,
  height: u32,
  viewport_pose: GoldenPose,
  cursors: Vec<u32>,
  splits: Vec<u32>,
  completed: Vec<u32>,
  tiles: Vec<GoldenTile>,
  words: Vec<u32>,
  frame_ack_words: Vec<u32>,
}

fn split_line_from_coords(x0: u32, y0: u32, x1: u32, y1: u32) -> SplitLine {
  if x0 == x1 {
    let left = Rect::new(Point::new(x0 - 1, y0), Size::new(1, y1 - y0));
    let right = Rect::new(Point::new(x0, y0), Size::new(1, y1 - y0));
    SplitLine::between(left, right)
  } else {
    let top = Rect::new(Point::new(x0, y0 - 1), Size::new(x1 - x0, 1));
    let bottom = Rect::new(Point::new(x0, y0), Size::new(x1 - x0, 1));
    SplitLine::between(top, bottom)
  }
}

#[test]
fn golden_binary_frames_and_acknowledgments_match_rust_encoder_bit_for_bit() {
  let raw = include_str!("binary-frames.golden.json");
  let cases: Vec<GoldenBinaryFrame> =
    serde_json::from_str(raw).expect("valid binary-frames.golden.json");
  assert!(!cases.is_empty());

  let mut scratch = Vec::new();
  for case in cases {
    let cursors: Vec<Point<u32>> =
      case.cursors.as_chunks::<2>().0.iter().map(|c| Point::new(c[0], c[1])).collect();
    let splits: Vec<SplitLine> = case
      .splits
      .as_chunks::<4>()
      .0
      .iter()
      .map(|s| split_line_from_coords(s[0], s[1], s[2], s[3]))
      .collect();
    let completed: Vec<Rect<u32>> = case
      .completed
      .as_chunks::<4>()
      .0
      .iter()
      .map(|r| Rect::new(Point::new(r[0], r[1]), Size::new(r[2], r[3])))
      .collect();

    let image = Arc::new(SafeImage::new(Size::new(case.width, case.height)));
    let view = image.as_view();
    let batch = view.dirty_batch();
    let mut tiles = Vec::with_capacity(case.tiles.len());
    for tile in &case.tiles {
      tiles.push(Rect::new(Point::new(tile.x, tile.y), Size::new(tile.width, tile.height)));
      for row in 0..tile.height {
        for col in 0..tile.width {
          let word = tile.pixels[(row * tile.width + col) as usize];
          let [r, g, b, alpha] = word.to_le_bytes();
          assert_eq!(alpha, 255, "golden pixel alpha must be 255 in case {}", case.name);
          view.set_pixel(Point::new(tile.x + col, tile.y + row), Rgb::new(r, g, b), &batch);
        }
      }
    }
    drop(batch);

    let frame = FrameUpdate {
      render_id: case.render_id,
      acknowledged_seq: case.acknowledged_seq,
      pass_index: case.pass_index,
      completed_passes: case.completed_passes,
      enabled_passes: case.enabled_passes,
      viewport_pose: ViewportPose::new(
        Point::new(case.viewport_pose.origin_x, case.viewport_pose.origin_y),
        case.viewport_pose.scale_inv,
      ),
      image,
      cursors,
      splits,
      completed,
      tiles,
    };

    encode_frame_into(case.frame_seq, &frame, &mut scratch);
    assert_eq!(scratch, encode_frame(case.frame_seq, &frame), "case {}", case.name);
    let (chunks, remainder) = scratch.as_chunks::<4>();
    assert_eq!(remainder, [0u8; 0], "case {}", case.name);
    let actual_words: Vec<u32> = chunks.iter().copied().map(u32::from_le_bytes).collect();
    assert_eq!(actual_words, case.words, "golden mismatch in case {}", case.name);

    let ack_bytes = encode_frame_ack(case.frame_seq);
    assert_eq!([u32::from_le_bytes(ack_bytes)], case.frame_ack_words.as_slice());
    assert_eq!(decode_frame_ack(&ack_bytes), Ok(case.frame_seq));
  }
}

#[test]
fn decode_frame_ack_rejects_non_four_byte_payloads() {
  for bad_len in [0_usize, 1, 3, 5, 8, 64] {
    let err = decode_frame_ack(&vec![0_u8; bad_len]).unwrap_err();
    assert_eq!(err, FrameAckDecodeError { actual_len: bad_len });
    assert!(err.to_string().contains("4-byte FrameAck"));
  }
}

#[test]
fn next_frame_seq_skips_zero_sentinel_on_initial_and_wrapping_increments() {
  assert_eq!(next_frame_seq(0), 1);
  assert_eq!(next_frame_seq(1), 2);
  assert_eq!(next_frame_seq(u32::MAX - 1), u32::MAX);
  assert_eq!(next_frame_seq(u32::MAX), 1);
}
