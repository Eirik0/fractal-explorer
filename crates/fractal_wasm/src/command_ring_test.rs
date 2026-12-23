#![forbid(unsafe_code)]

use std::thread;

use fractal_core::Size;
use fractal_state::wire::ClientCommand;
#[cfg(not(miri))]
use proptest::prelude::*;

use super::*;

impl CommandRing {
  #[must_use]
  pub(crate) fn invalid_count(&self) -> u32 {
    self.header[COMMAND_RING_INVALID_COUNT_INDEX].load(Ordering::Relaxed)
  }

  /// Writes `payload` into the next free ring slot using the exact `Relaxed` payload -> `Release`
  /// `write_index` protocol used by the TypeScript producer. Returns `false` if full or invalid
  /// size.
  pub(crate) fn try_push_bytes(&self, payload: &[u8]) -> bool {
    if payload.is_empty() || payload.len() > COMMAND_SLOT_MAX_BYTES {
      return false;
    }
    let write_index = self.header[COMMAND_RING_WRITE_INDEX].load(Ordering::Relaxed);
    let read_index = self.header[COMMAND_RING_READ_INDEX].load(Ordering::Acquire);
    #[expect(clippy::cast_possible_truncation, reason = "COMMAND_RING_CAPACITY == 64 fits in u32")]
    let capacity_u32 = COMMAND_RING_CAPACITY as u32;
    if write_index.wrapping_sub(read_index) >= capacity_u32 {
      return false;
    }

    let slot = (write_index as usize) & COMMAND_RING_MASK;
    let slot_bytes = &self.bytes.as_chunks::<COMMAND_SLOT_MAX_BYTES>().0[slot];
    for (destination, &byte) in slot_bytes[..payload.len()].iter().zip(payload) {
      destination.store(byte, Ordering::Relaxed);
    }
    #[expect(
      clippy::cast_possible_truncation,
      reason = "payload.len() <= COMMAND_SLOT_MAX_BYTES (16_384) fits in u32"
    )]
    let len_u32 = payload.len() as u32;
    self.lengths[slot].store(len_u32, Ordering::Relaxed);
    self.header[COMMAND_RING_WRITE_INDEX].store(write_index.wrapping_add(1), Ordering::Release);
    true
  }
}

#[test]
fn command_ring_handles_capacity_wraparound_and_invalid_payload_recovery() {
  let ring = CommandRing::new();
  assert!(!ring.header_ptr().is_null());
  assert!(!ring.lengths_ptr().is_null());
  assert!(!ring.bytes_ptr().is_null());

  let mut scratch = Vec::new();
  assert_eq!(ring.pop_next(&mut scratch), CommandPop::Empty);
  assert!(!ring.try_push_bytes(b""));
  assert!(!ring.try_push_bytes(&vec![b'a'; COMMAND_SLOT_MAX_BYTES + 1]));

  // Start near u32::MAX to exercise wrapping u32 index arithmetic across 0.
  let start = u32::MAX - 3;
  ring.header[COMMAND_RING_WRITE_INDEX].store(start, Ordering::Relaxed);
  ring.header[COMMAND_RING_READ_INDEX].store(start, Ordering::Relaxed);

  for offset in 0..COMMAND_RING_CAPACITY {
    let seq = u32::try_from(offset + 1).unwrap();
    let payload = format!(r#"{{"seq":{seq},"command":{{"type":"7"}}}}"#);
    assert!(ring.try_push_bytes(payload.as_bytes()));
  }
  // 65th push while full must reject without clobbering unread slots.
  assert!(!ring.try_push_bytes(br#"{"seq":999,"command":{"type":"7"}}"#));

  for offset in 0..COMMAND_RING_CAPACITY {
    let seq = u32::try_from(offset + 1).unwrap();
    assert_eq!(
      ring.pop_next(&mut scratch),
      CommandPop::Command {
        sequenced: SequencedClientCommand { seq, command: ClientCommand::ResetView },
      }
    );
  }
  assert_eq!(ring.pop_next(&mut scratch), CommandPop::Empty);

  // Invalid UTF-8 and out-of-range commands increment invalid_count and advance cleanly.
  assert!(ring.try_push_bytes(&[0xFF, 0xFE]));
  assert!(ring.try_push_bytes(br#"{"seq":1,"command":{"type":"0","width":0,"height":10}}"#));
  assert!(ring.try_push_bytes(br#"{"seq":2,"command":{"type":"0","width":80,"height":60}}"#));

  assert_eq!(ring.pop_next(&mut scratch), CommandPop::RejectedInvalid);
  assert_eq!(ring.pop_next(&mut scratch), CommandPop::RejectedInvalid);
  assert_eq!(ring.invalid_count(), 2);
  assert_eq!(
    ring.pop_next(&mut scratch),
    CommandPop::Command {
      sequenced: SequencedClientCommand {
        seq: 2,
        command: ClientCommand::Resize { size: Size::new(80, 60) },
      },
    }
  );

  // Out-of-bounds slot lengths (0, MAX + 1, MAX + 2) reject cleanly while exact MAX-byte slots
  // pass.
  ring.header[COMMAND_RING_READ_INDEX].store(0, Ordering::Relaxed);
  ring.header[COMMAND_RING_WRITE_INDEX].store(0, Ordering::Relaxed);
  ring.lengths[0].store(0, Ordering::Relaxed);
  ring.lengths[1].store(u32::try_from(COMMAND_SLOT_MAX_BYTES + 1).unwrap(), Ordering::Relaxed);
  ring.lengths[2].store(u32::try_from(COMMAND_SLOT_MAX_BYTES + 2).unwrap(), Ordering::Relaxed);
  ring.header[COMMAND_RING_WRITE_INDEX].store(3, Ordering::Release);
  assert_eq!(ring.pop_next(&mut scratch), CommandPop::RejectedInvalid);
  assert_eq!(ring.pop_next(&mut scratch), CommandPop::RejectedInvalid);
  assert_eq!(ring.pop_next(&mut scratch), CommandPop::RejectedInvalid);

  let prefix = br#"{"seq":9,"command":{"type":"7"}}"#;
  let mut exact_max_payload = vec![b' '; COMMAND_SLOT_MAX_BYTES];
  exact_max_payload[..prefix.len()].copy_from_slice(prefix);
  assert!(ring.try_push_bytes(&exact_max_payload));
  assert_eq!(
    ring.pop_next(&mut scratch),
    CommandPop::Command {
      sequenced: SequencedClientCommand { seq: 9, command: ClientCommand::ResetView },
    }
  );
}

#[test]
fn command_ring_concurrent_spsc_preserves_fifo_order() {
  let ring = CommandRing::new();
  let total_messages = if cfg!(miri) { 16_u32 } else { 160_u32 };

  thread::scope(|scope| {
    let producer = scope.spawn(|| {
      for seq in 1..=total_messages {
        let payload = format!(r#"{{"seq":{seq},"command":{{"type":"7"}}}}"#);
        while !ring.try_push_bytes(payload.as_bytes()) {
          thread::yield_now();
        }
      }
    });

    let mut scratch = Vec::new();
    let mut received = 0_u32;
    while received < total_messages {
      match ring.pop_next(&mut scratch) {
        CommandPop::Command { sequenced } => {
          received += 1;
          assert_eq!(sequenced.seq, received);
          assert_eq!(sequenced.command, ClientCommand::ResetView);
        }
        CommandPop::Empty => thread::yield_now(),
        CommandPop::RejectedInvalid => panic!("unexpected invalid slot"),
      }
    }
    producer.join().unwrap();
  });
}

#[cfg(not(miri))]
proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_command_ring_never_panics_on_arbitrary_bytes_and_recovers(
    blobs in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 1..=128), 1..=20),
  ) {
    let ring = CommandRing::new();
    let mut scratch = Vec::new();
    for blob in &blobs {
      assert!(ring.try_push_bytes(blob));
    }
    assert!(ring.try_push_bytes(br#"{"seq":77,"command":{"type":"7"}}"#));

    let mut saw_valid_tail = false;
    loop {
      let outcome = ring.pop_next(&mut scratch);
      if outcome == CommandPop::Empty {
        break;
      }
      if let CommandPop::Command { sequenced } = outcome
        && sequenced.seq == 77
      {
        saw_valid_tail = true;
      }
    }
    prop_assert!(saw_valid_tail);
  }
}
