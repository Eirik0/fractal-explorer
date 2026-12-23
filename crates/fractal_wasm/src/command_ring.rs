//! Bounded lock-free SPSC shared-memory command ring carrying UTF-8 [`SequencedClientCommand`]
//! envelopes from JavaScript into a parked or cooperative Wasm Coordinator without starving JS
//! `onmessage`.

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};

use fractal_state::wire::{SequencedClientCommand, parse_client_command};

use crate::abi::{
  COMMAND_RING_HEADER_WORDS,
  COMMAND_RING_INVALID_COUNT_INDEX,
  COMMAND_RING_READ_INDEX,
  COMMAND_RING_WRITE_INDEX,
};

#[cfg(not(miri))]
pub(crate) const COMMAND_RING_CAPACITY: usize = 64;
#[cfg(miri)]
pub(crate) const COMMAND_RING_CAPACITY: usize = 8;

#[cfg(not(miri))]
pub(crate) const COMMAND_SLOT_MAX_BYTES: usize = 16_384;
#[cfg(miri)]
pub(crate) const COMMAND_SLOT_MAX_BYTES: usize = 256;

const COMMAND_RING_MASK: usize = COMMAND_RING_CAPACITY - 1;

const _: () = {
  assert!(COMMAND_RING_CAPACITY.is_power_of_two());
  assert!(COMMAND_SLOT_MAX_BYTES > 0);
};

#[derive(Debug, PartialEq)]
pub(crate) enum CommandPop {
  Empty,
  Command { sequenced: SequencedClientCommand },
  RejectedInvalid,
}

#[derive(Debug)]
pub(crate) struct CommandRing {
  header: [AtomicU32; COMMAND_RING_HEADER_WORDS],
  lengths: [AtomicU32; COMMAND_RING_CAPACITY],
  bytes: Box<[AtomicU8]>,
}

impl CommandRing {
  #[must_use]
  pub(crate) fn new() -> Self {
    let total_bytes = COMMAND_RING_CAPACITY * COMMAND_SLOT_MAX_BYTES;
    let bytes = (0..total_bytes).map(|_| AtomicU8::new(0)).collect::<Vec<_>>().into_boxed_slice();
    Self {
      header: std::array::from_fn(|_| AtomicU32::new(0)),
      lengths: std::array::from_fn(|_| AtomicU32::new(0)),
      bytes,
    }
  }

  #[must_use]
  pub(crate) const fn header_ptr(&self) -> *const AtomicU32 {
    self.header.as_ptr()
  }

  #[must_use]
  pub(crate) const fn lengths_ptr(&self) -> *const AtomicU32 {
    self.lengths.as_ptr()
  }

  #[must_use]
  pub(crate) const fn bytes_ptr(&self) -> *const AtomicU8 {
    self.bytes.as_ptr()
  }

  /// Pops and validates one command slot into `scratch`, advancing `read_index` even on malformed
  /// UTF-8 or out-of-range wire payloads so invalid commands never wedge the Coordinator loop.
  pub(crate) fn pop_next(&self, scratch: &mut Vec<u8>) -> CommandPop {
    let read_index = self.header[COMMAND_RING_READ_INDEX].load(Ordering::Relaxed);
    let write_index = self.header[COMMAND_RING_WRITE_INDEX].load(Ordering::Acquire);
    if read_index == write_index {
      return CommandPop::Empty;
    }

    #[expect(clippy::cast_possible_truncation, reason = "COMMAND_RING_CAPACITY == 64 fits in u32")]
    let capacity_u32 = COMMAND_RING_CAPACITY as u32;
    assert!(
      write_index.wrapping_sub(read_index) <= capacity_u32,
      "SPSC command ring write_index exceeded ring capacity"
    );

    let slot = (read_index as usize) & COMMAND_RING_MASK;
    let raw_len = self.lengths[slot].load(Ordering::Relaxed) as usize;
    if raw_len == 0 || raw_len > COMMAND_SLOT_MAX_BYTES {
      self.header[COMMAND_RING_READ_INDEX].store(read_index.wrapping_add(1), Ordering::Release);
      self.header[COMMAND_RING_INVALID_COUNT_INDEX].fetch_add(1, Ordering::Relaxed);
      return CommandPop::RejectedInvalid;
    }

    scratch.clear();
    scratch.reserve(raw_len);
    let slot_bytes = &self.bytes.as_chunks::<COMMAND_SLOT_MAX_BYTES>().0[slot];
    for atom in &slot_bytes[..raw_len] {
      scratch.push(atom.load(Ordering::Relaxed));
    }
    self.header[COMMAND_RING_READ_INDEX].store(read_index.wrapping_add(1), Ordering::Release);

    let Ok(json_str) = std::str::from_utf8(scratch) else {
      self.header[COMMAND_RING_INVALID_COUNT_INDEX].fetch_add(1, Ordering::Relaxed);
      return CommandPop::RejectedInvalid;
    };
    let Ok(sequenced) = parse_client_command(json_str) else {
      self.header[COMMAND_RING_INVALID_COUNT_INDEX].fetch_add(1, Ordering::Relaxed);
      return CommandPop::RejectedInvalid;
    };
    CommandPop::Command { sequenced }
  }
}

#[cfg(test)]
#[path = "command_ring_test.rs"]
mod tests;
