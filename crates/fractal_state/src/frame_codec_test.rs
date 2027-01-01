use std::sync::Arc;

use fractal_core::{DirtyTile, Point, Rect, Rgb, SafeImage, Size, ViewportPose};
use fractal_engine::render::{ActiveWorker, FrameUpdate, OverlayRect};
use serde::Deserialize;

use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoldenPose {
  center_x: f64,
  center_y: f64,
  scale_inv: f64,
  rotation: f64,
}

#[derive(Debug, Deserialize)]
struct GoldenTile {
  x: u32,
  y: u32,
  width: u32,
  height: u32,
  step: u8,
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
  pass_progress: [u8; PASS_COUNT],
  width: u32,
  height: u32,
  viewport_pose: GoldenPose,
  surface_epoch: u32,
  pan_x: i32,
  pan_y: i32,
  workers: Vec<u32>,
  splits: Vec<u32>,
  completed: Vec<u32>,
  tiles: Vec<GoldenTile>,
  words: Vec<u32>,
  frame_ack_words: Vec<u32>,
}

fn active_worker_from_words(words: &[u32; ACTIVE_WORKER_WORDS]) -> ActiveWorker {
  let packed = words[0];
  let cursor = if words[2] == NO_CURSOR_COORD && words[3] == NO_CURSOR_COORD {
    None
  } else {
    Some(Point::new(words[2], words[3]))
  };
  ActiveWorker {
    worker_id: packed & 0xffff,
    pass_index: packed >> 16,
    task_id: words[1],
    bounds: Rect::new(Point::new(words[4], words[5]), Size::new(words[6], words[7])),
    cursor,
  }
}

fn overlay_rect_from_words(words: &[u32; OVERLAY_RECT_WORDS]) -> OverlayRect {
  let packed = words[0];
  OverlayRect::new(
    packed & 0xffff,
    packed >> 16,
    Rect::new(Point::new(words[1], words[2]), Size::new(words[3], words[4])),
  )
}

fn build_golden_frame(case: &GoldenBinaryFrame) -> FrameUpdate {
  let workers: Vec<ActiveWorker> = case
    .workers
    .as_chunks::<ACTIVE_WORKER_WORDS>()
    .0
    .iter()
    .map(active_worker_from_words)
    .collect();
  let splits: Vec<OverlayRect> =
    case.splits.as_chunks::<OVERLAY_RECT_WORDS>().0.iter().map(overlay_rect_from_words).collect();
  let completed: Vec<OverlayRect> = case
    .completed
    .as_chunks::<OVERLAY_RECT_WORDS>()
    .0
    .iter()
    .map(overlay_rect_from_words)
    .collect();

  let image = Arc::new(SafeImage::new(Size::new(case.width, case.height)));
  let view = image.as_view();
  let batch = view.dirty_batch(1);
  let mut tiles = Vec::with_capacity(case.tiles.len());
  for tile in &case.tiles {
    let step_u32 = u32::from(tile.step);
    let grid_w = tile.width.div_ceil(step_u32);
    let grid_h = tile.height.div_ceil(step_u32);
    tiles.push(DirtyTile::new(
      Rect::new(Point::new(tile.x, tile.y), Size::new(tile.width, tile.height)),
      tile.step,
    ));
    for row in 0..grid_h {
      for column in 0..grid_w {
        let word = tile.pixels[(row * grid_w + column) as usize];
        let [r, g, b, alpha] = word.to_le_bytes();
        assert_eq!(alpha, 255, "golden pixel alpha must be 255 in case {}", case.name);
        view.fill_rect(
          Rect::new(
            Point::new(tile.x + column * step_u32, tile.y + row * step_u32),
            Size::new(
              step_u32.min(tile.width - column * step_u32),
              step_u32.min(tile.height - row * step_u32),
            ),
          ),
          Rgb::new(r, g, b),
          &batch,
        );
      }
    }
  }
  drop(batch);

  FrameUpdate {
    render_id: case.render_id,
    acknowledged_seq: case.acknowledged_seq,
    pass_index: case.pass_index,
    completed_passes: case.completed_passes,
    enabled_passes: case.enabled_passes,
    pass_progress: case.pass_progress,
    viewport_pose: ViewportPose::new(
      Point::new(case.viewport_pose.center_x, case.viewport_pose.center_y),
      case.viewport_pose.scale_inv,
      case.viewport_pose.rotation,
    ),
    surface_epoch: case.surface_epoch,
    pan_x: case.pan_x,
    pan_y: case.pan_y,
    image,
    workers,
    splits,
    completed,
    tiles,
  }
}

#[test]
fn golden_binary_frames_and_acknowledgments_match_rust_encoder_bit_for_bit() {
  let raw = include_str!("binary-frames.golden.json");
  let cases: Vec<GoldenBinaryFrame> =
    serde_json::from_str(raw).expect("valid binary-frames.golden.json");
  assert!(!cases.is_empty());

  for case in cases {
    let frame = build_golden_frame(&case);
    let encoded = encode_frame(case.frame_seq, &frame);
    let (chunks, remainder) = encoded.as_chunks::<4>();
    assert_eq!(remainder, [0u8; 0], "case {}", case.name);
    let actual_words: Vec<u32> = chunks.iter().copied().map(u32::from_le_bytes).collect();
    assert_eq!(actual_words, case.words, "golden mismatch in case {}", case.name);
    assert_eq!(
      actual_words[FRAME_PASS_PROGRESS_OFFSET_WORDS + 3] >> 8,
      0,
      "trailing passProgress padding bytes must be zero in case {}",
      case.name
    );

    let ack_bytes = encode_frame_ack(case.frame_seq);
    assert_eq!([u32::from_le_bytes(ack_bytes)], case.frame_ack_words.as_slice());
    assert_eq!(decode_frame_ack(&ack_bytes), Ok(case.frame_seq));
  }
}

#[test]
fn decode_frame_ack_rejects_non_four_byte_payloads() {
  for bad_len in [0_usize, 1, 3, 5, 8, 64] {
    let error = decode_frame_ack(&vec![0_u8; bad_len]).unwrap_err();
    assert_eq!(error, FrameAckDecodeError { actual_len: bad_len });
    assert!(error.to_string().contains("4-byte FrameAck"));
  }
}

#[test]
fn next_frame_seq_skips_zero_sentinel_on_initial_and_wrapping_increments() {
  assert_eq!(next_frame_seq(0), 1);
  assert_eq!(next_frame_seq(1), 2);
  assert_eq!(next_frame_seq(u32::MAX - 1), u32::MAX);
  assert_eq!(next_frame_seq(u32::MAX), 1);
}

#[test]
fn pack_worker_pass_encodes_worker_low_and_pass_high() {
  assert_eq!(pack_worker_pass(0, 0), 0);
  assert_eq!(pack_worker_pass(0x002a, 7), (7 << 16) | 0x002a);
  assert_eq!(pack_worker_pass(u32::from(u16::MAX), u32::from(u16::MAX)), u32::MAX);
}

#[test]
fn pack_tile_width_step_encodes_width_low_and_step_code_high() {
  for (step, expected_code) in [(1_u8, 0_u32), (2, 1), (4, 2), (8, 3), (16, 4), (32, 5), (64, 6)] {
    for width in [1_u32, 64, 3_840, TILE_WIDTH_MASK] {
      let packed = pack_tile_width_step(width, step);
      assert_eq!(packed, width | (expected_code << TILE_STEP_SHIFT));
    }
  }
}

#[test]
#[should_panic(expected = "invalid dirty tile step")]
fn pack_tile_width_step_rejects_non_power_of_two_step() {
  std::hint::black_box(pack_tile_width_step(64, 3));
}

#[test]
#[should_panic(expected = "invalid dirty tile step")]
fn pack_tile_width_step_rejects_step_above_tile_size() {
  std::hint::black_box(pack_tile_width_step(64, 128));
}

#[test]
#[should_panic(expected = "worker_id must fit in u16")]
fn pack_worker_pass_rejects_worker_id_overflow() {
  std::hint::black_box(pack_worker_pass(u32::from(u16::MAX) + 1, 0));
}

#[test]
fn encode_pass_progress_words_packs_thirteen_bytes_and_zero_pads_trailing_three_bytes() {
  let encoded = encode_pass_progress_words([u8::MAX; PASS_COUNT]);
  assert_eq!(encoded, [u32::MAX, u32::MAX, u32::MAX, u32::from(u8::MAX)]);
  assert_eq!(encoded[PASS_PROGRESS_WORDS - 1] >> 8, 0);
}

#[test]
#[should_panic(expected = "exceeds frame width")]
fn encode_frame_rejects_out_of_bounds_overlay_rect() {
  let frame = FrameUpdate {
    render_id: 1,
    acknowledged_seq: 1,
    pass_index: 6,
    completed_passes: 0,
    enabled_passes: 1 << 6,
    pass_progress: [0_u8; PASS_COUNT],
    viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 1.0, 0.0),
    surface_epoch: 1,
    pan_x: 0,
    pan_y: 0,
    image: Arc::new(SafeImage::new(Size::new(4, 4))),
    workers: Vec::new(),
    splits: vec![OverlayRect::new(0, 6, Rect::new(Point::new(2, 0), Size::new(4, 2)))],
    completed: Vec::new(),
    tiles: Vec::new(),
  };
  std::hint::black_box(encode_frame(1, &frame));
}

#[test]
#[should_panic(expected = "disabled pass must report zero pass_progress")]
fn encode_frame_rejects_nonzero_progress_on_disabled_pass() {
  let mut pass_progress = [0_u8; PASS_COUNT];
  pass_progress[0] = 1;
  let frame = FrameUpdate {
    render_id: 1,
    acknowledged_seq: 1,
    pass_index: 6,
    completed_passes: 0,
    enabled_passes: 1 << 6,
    pass_progress,
    viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 1.0, 0.0),
    surface_epoch: 1,
    pan_x: 0,
    pan_y: 0,
    image: Arc::new(SafeImage::new(Size::new(4, 4))),
    workers: Vec::new(),
    splits: Vec::new(),
    completed: Vec::new(),
    tiles: Vec::new(),
  };
  std::hint::black_box(encode_frame(1, &frame));
}

#[test]
#[should_panic(expected = "completed pass must report full pass_progress")]
fn encode_frame_rejects_incomplete_progress_on_completed_pass() {
  let mut pass_progress = [0_u8; PASS_COUNT];
  pass_progress[6] = 254;
  let frame = FrameUpdate {
    render_id: 1,
    acknowledged_seq: 1,
    pass_index: 6,
    completed_passes: 1 << 6,
    enabled_passes: 1 << 6,
    pass_progress,
    viewport_pose: ViewportPose::new(Point::new(0.0, 0.0), 1.0, 0.0),
    surface_epoch: 1,
    pan_x: 0,
    pan_y: 0,
    image: Arc::new(SafeImage::new(Size::new(4, 4))),
    workers: Vec::new(),
    splits: Vec::new(),
    completed: Vec::new(),
    tiles: Vec::new(),
  };
  std::hint::black_box(encode_frame(1, &frame));
}
