#![forbid(unsafe_code)]

use std::thread;

use super::*;

#[test]
fn sanitize_clock_micros_handles_non_finite_negative_and_overflow_bounds() {
  assert_eq!(sanitize_clock_micros(f64::NAN), 0);
  assert_eq!(sanitize_clock_micros(f64::INFINITY), 0);
  assert_eq!(sanitize_clock_micros(f64::NEG_INFINITY), 0);
  assert_eq!(sanitize_clock_micros(-25.0), 0);
  assert_eq!(sanitize_clock_micros(0.0), 0);
  assert_eq!(sanitize_clock_micros(1_234.9), 1_234);
  assert_eq!(sanitize_clock_micros(1.0e30), u64::MAX);
}

#[test]
fn ffi_exports_enforce_pre_init_zero_guards_alignment_and_both_runtime_loops() {
  assert_pre_init_and_allocator_contracts();

  assert_eq!(init_runtime(0, 4_096), 0);
  assert_eq!(init_runtime(1, 1), 1);
  assert_eq!(init_runtime(2, 4_096), 0);

  assert_post_init_pointer_alignments();
  assert_cooperative_ffi_yield_and_completion();
  assert_blocking_ffi_loops();
}

fn assert_pre_init_and_allocator_contracts() {
  assert_eq!(governed_max_pixels_ffi(4_096), 8_388_608);
  assert_eq!(command_ring_capacity(), u32::try_from(COMMAND_RING_CAPACITY).unwrap());
  assert_eq!(command_slot_max_bytes(), u32::try_from(COMMAND_SLOT_MAX_BYTES).unwrap());
  assert_eq!(frame_max_cursors(), u32::try_from(MAX_FRAME_CURSORS).unwrap());
  assert_eq!(frame_max_splits(), u32::try_from(MAX_FRAME_SPLITS).unwrap());
  assert_eq!(frame_max_completed(), u32::try_from(MAX_FRAME_COMPLETED).unwrap());
  assert_eq!(frame_max_tiles(), u32::try_from(MAX_FRAME_TILES).unwrap());

  assert_eq!(MAX_FFI_ALLOC_BYTES, 16_777_216);
  assert_eq!(alloc_aligned(0, 16), 0);
  assert_eq!(alloc_aligned(64, 3), 0);
  assert_eq!(alloc_aligned(16_777_217, 16), 0);
  #[cfg(not(miri))]
  {
    let slab = alloc_aligned(256, 64);
    assert_ne!(slab, 0);
    assert_eq!(slab % 64, 0);
    let max_slab = alloc_aligned(16_777_216, 16);
    assert_ne!(max_slab, 0);
  }

  assert_eq!(server_init_json_ptr(), 0);
  assert_eq!(server_init_json_len(), 0);
  assert_eq!(doorbell_ptr(), 0);
  assert_eq!(command_ring_header_ptr(), 0);
  assert_eq!(command_ring_lengths_ptr(), 0);
  assert_eq!(command_ring_bytes_ptr(), 0);
  assert_eq!(frame_slot_control_ptr(), 0);
  assert_eq!(frame_slot_header_ptr(), 0);
  assert_eq!(frame_slot_cursors_ptr(), 0);
  assert_eq!(frame_slot_splits_ptr(), 0);
  assert_eq!(frame_slot_completed_ptr(), 0);
  assert_eq!(frame_slot_tiles_ptr(), 0);
  assert_eq!(step_cooperative_slice(1_000), 0);
  assert_eq!(ack_cooperative_frame(1), 0);
}

fn assert_post_init_pointer_alignments() {
  assert_ne!(server_init_json_ptr(), 0);
  assert!(server_init_json_len() > 32);
  assert_ne!(doorbell_ptr(), 0);
  assert_eq!(doorbell_ptr() % 4, 0);
  assert_ne!(command_ring_header_ptr(), 0);
  assert_eq!(command_ring_header_ptr() % 4, 0);
  assert_ne!(command_ring_lengths_ptr(), 0);
  assert_eq!(command_ring_lengths_ptr() % 4, 0);
  assert_ne!(command_ring_bytes_ptr(), 0);
  assert_ne!(frame_slot_control_ptr(), 0);
  assert_eq!(frame_slot_control_ptr() % 4, 0);
  assert_ne!(frame_slot_header_ptr(), 0);
  assert_eq!(frame_slot_header_ptr() % 8, 0);
  assert_ne!(frame_slot_cursors_ptr(), 0);
  assert_ne!(frame_slot_splits_ptr(), 0);
  assert_ne!(frame_slot_completed_ptr(), 0);
  assert_ne!(frame_slot_tiles_ptr(), 0);
}

fn assert_cooperative_ffi_yield_and_completion() {
  let rt = RUNTIME.get().unwrap();
  assert!(rt.command_ring().try_push_bytes(
    br#"{"seq":1,"command":{"type":"4","maxIterations":8,"strategy":"0","passMask":32}}"#
  ));
  assert!(
    rt.command_ring().try_push_bytes(br#"{"seq":2,"command":{"type":"0","width":16,"height":16}}"#)
  );

  // Small budget (500 us == 1 fallback tick) forces cooperative yield (PublishedRunning == 3).
  assert_eq!(step_cooperative_slice(500), 3);
  assert!(rt.frame_slot().try_acquire_read());
  let first_seq = rt.frame_slot().header_word(0);
  rt.frame_slot().release_read(rt.doorbell());

  // Complete remaining slices while holding first_seq unacknowledged, then flush via FFI
  // ackCooperativeFrame.
  for _ in 0..16 {
    if step_cooperative_slice(100_000) == 0 {
      break;
    }
  }
  assert_eq!(ack_cooperative_frame(first_seq), 1);
  assert!(rt.frame_slot().try_acquire_read());
  let final_seq = rt.frame_slot().header_word(0);
  rt.frame_slot().release_read(rt.doorbell());
  assert_eq!(ack_cooperative_frame(final_seq), 0);
}

fn assert_blocking_ffi_loops() {
  let rt = RUNTIME.get().unwrap();
  run_worker_loop(99);
  thread::scope(|scope| {
    let coord = scope.spawn(|| run_coordinator_loop());
    let worker = scope.spawn(|| run_worker_loop(0));

    assert!(
      rt.command_ring()
        .try_push_bytes(br#"{"seq":10,"command":{"type":"0","width":2,"height":2}}"#)
    );
    rt.doorbell().bump_and_wake_one();

    loop {
      if rt.frame_slot().try_acquire_read() {
        let frame_seq = rt.frame_slot().header_word(0);
        let ack_seq = rt.frame_slot().header_word(2);
        let completed = rt.frame_slot().header_word(4);
        let enabled = rt.frame_slot().header_word(5);
        rt.frame_slot().release_read(rt.doorbell());
        rt.frame_slot().record_ack(frame_seq, rt.doorbell());
        if ack_seq == 10 && completed == enabled && enabled != 0 {
          break;
        }
      } else {
        thread::yield_now();
      }
    }

    request_shutdown();
    coord.join().unwrap();
    worker.join().unwrap();
  });
}
