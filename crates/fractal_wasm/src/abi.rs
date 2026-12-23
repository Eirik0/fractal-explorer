//! Cross-language shared-memory linear-memory word offsets, slot state tags, and cooperative slice
//! status flags (`[[contracts]]`-compatible integer literals verified against `frame_codec`).

#![forbid(unsafe_code)]

use fractal_state::frame_codec::FRAME_HEADER_WORDS;

pub const WASM_PAGE_BYTES: u64 = 65_536;
pub const WASM_STACK_ALIGNMENT: u32 = 16;

pub const COMMAND_RING_HEADER_WORDS: usize = 3;
pub const COMMAND_RING_WRITE_INDEX: usize = 0;
pub const COMMAND_RING_READ_INDEX: usize = 1;
pub const COMMAND_RING_INVALID_COUNT_INDEX: usize = 2;

pub const FRAME_SLOT_EMPTY: u32 = 0;
pub const FRAME_SLOT_READY: u32 = 1;
pub const FRAME_SLOT_READING: u32 = 2;

pub const FRAME_SLOT_CONTROL_WORDS: usize = 3;
pub const FRAME_SLOT_CONTROL_STATE_INDEX: usize = 0;
pub const FRAME_SLOT_CONTROL_SENT_SEQ_INDEX: usize = 1;
pub const FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX: usize = 2;

pub const FRAME_SLOT_HEADER_WORDS: usize = 23;
pub const FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD: usize = 18;
pub const FRAME_SLOT_STRIDE_PIXELS_WORD: usize = 19;
pub const FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD: usize = 20;
pub const FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD: usize = 21;
pub const FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD: usize = 22;

pub const COOP_STEP_IDLE: u32 = 0;
pub const COOP_STEP_PUBLISHED_BIT: u32 = 1;
pub const COOP_STEP_RUNNING_BIT: u32 = 2;
pub const COOP_STEP_PUBLISHED_RUNNING: u32 = 3;

const _: () = {
  assert!(WASM_PAGE_BYTES.is_power_of_two());
  assert!(WASM_STACK_ALIGNMENT.is_power_of_two());
  assert!(COMMAND_RING_WRITE_INDEX < COMMAND_RING_HEADER_WORDS);
  assert!(COMMAND_RING_READ_INDEX < COMMAND_RING_HEADER_WORDS);
  assert!(COMMAND_RING_INVALID_COUNT_INDEX < COMMAND_RING_HEADER_WORDS);
  assert!(FRAME_SLOT_CONTROL_STATE_INDEX < FRAME_SLOT_CONTROL_WORDS);
  assert!(FRAME_SLOT_CONTROL_SENT_SEQ_INDEX < FRAME_SLOT_CONTROL_WORDS);
  assert!(FRAME_SLOT_CONTROL_ACKED_SEQ_INDEX < FRAME_SLOT_CONTROL_WORDS);
  assert!(FRAME_SLOT_PIXELS_BYTE_OFFSET_WORD == FRAME_HEADER_WORDS);
  assert!(FRAME_SLOT_STRIDE_PIXELS_WORD == FRAME_HEADER_WORDS + 1);
  assert!(FRAME_SLOT_WORKERS_BYTE_OFFSET_WORD == FRAME_HEADER_WORDS + 2);
  assert!(FRAME_SLOT_SPLITS_BYTE_OFFSET_WORD == FRAME_HEADER_WORDS + 3);
  assert!(FRAME_SLOT_COMPLETED_BYTE_OFFSET_WORD == FRAME_HEADER_WORDS + 4);
  assert!(FRAME_SLOT_HEADER_WORDS == FRAME_HEADER_WORDS + 5);
  assert!(COOP_STEP_PUBLISHED_BIT | COOP_STEP_RUNNING_BIT == COOP_STEP_PUBLISHED_RUNNING);
};
