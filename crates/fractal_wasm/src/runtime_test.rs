#![forbid(unsafe_code)]

use std::cell::Cell;
use std::thread;

use super::*;

fn push_cmd(rt: &WasmRuntime, json: &str) {
  assert!(rt.command_ring().try_push_bytes(json.as_bytes()));
  rt.doorbell().bump_and_wake_one();
}

#[test]
fn runtime_helpers_enforce_thread_ceiling_and_idle_timeout() {
  let capped_rt = WasmRuntime::new(NonZeroU32::new(128).unwrap(), 1);
  let init_str = std::str::from_utf8(capped_rt.server_init_json()).unwrap();
  assert!(init_str.contains(r#""maxThreads":64"#));

  assert_eq!(coordinator_wait_timeout(true, true), Some(ACTIVE_POLL_CADENCE));
  assert_eq!(coordinator_wait_timeout(true, false), None);
  assert_eq!(coordinator_wait_timeout(false, true), None);
  assert_eq!(coordinator_wait_timeout(false, false), None);
}

#[test]
fn threaded_coordinator_coalesces_bursts_rejects_over_budget_resizes_and_reallocates_cleanly() {
  // 1 Wasm page (64 KiB) -> governed budget of 2,048 pixels.
  let max_threads = NonZeroU32::new(3).unwrap();
  let rt = WasmRuntime::new(max_threads, 1);
  let init_str = std::str::from_utf8(rt.server_init_json()).unwrap();
  assert!(init_str.contains(r#""maxThreads":3"#));
  assert_eq!(
    rt.step_cooperative_slice(1_000, &|| 0),
    CooperativeStep::Idle,
    "multi-worker runtime must ignore cooperative single-thread stepping"
  );
  assert!(!rt.ack_cooperative_frame(1));

  thread::scope(|scope| {
    #[cfg(miri)]
    const VALID_RESIZE: (u32, u32) = (16, 8);
    #[cfg(not(miri))]
    const VALID_RESIZE: (u32, u32) = (64, 32);

    let coord = scope.spawn(|| rt.run_coordinator_loop());
    let w0 = scope.spawn(|| rt.run_worker_loop(0));
    let w1 = scope.spawn(|| rt.run_worker_loop(1));
    let w2 = scope.spawn(|| rt.run_worker_loop(2));

    // Push a burst: malformed bytes, fast single-pass Scanline settings, an out-of-budget 200x100
    // resize (20,000 px > 2,048 px cap, rejected at boundary without split-brain downscaling), an
    // in-budget resize, a second out-of-budget 65x32 resize (2,080 px > 2,048 px cap) during burst
    // coalescing, and a Pan offset.
    assert!(rt.command_ring().try_push_bytes(&[0xFF]));
    push_cmd(
      &rt,
      r#"{"seq":1,"command":{"type":"4","maxIterations":12,"strategy":"0","passMask":32}}"#,
    );
    push_cmd(&rt, r#"{"seq":2,"command":{"type":"0","width":200,"height":100}}"#);
    let valid_resize_cmd = format!(
      r#"{{"seq":3,"command":{{"type":"0","width":{},"height":{}}}}}"#,
      VALID_RESIZE.0, VALID_RESIZE.1
    );
    push_cmd(&rt, &valid_resize_cmd);
    push_cmd(&rt, r#"{"seq":4,"command":{"type":"0","width":65,"height":32}}"#);
    push_cmd(&rt, r#"{"seq":5,"command":{"type":"1","dx":0.05,"dy":-0.05}}"#);

    let (first_frame_seq, rendered_w, rendered_h) = wait_for_completed_frame(&rt, 5);
    assert!(first_frame_seq >= 1);
    assert_eq!((rendered_w, rendered_h), VALID_RESIZE);

    // Spatial/config no-op (resizing to the exact active dimensions) must still advance
    // acknowledged_seq and increment frame_seq without deadlocking.
    let noop_resize_cmd = format!(
      r#"{{"seq":6,"command":{{"type":"0","width":{},"height":{}}}}}"#,
      VALID_RESIZE.0, VALID_RESIZE.1
    );
    push_cmd(&rt, &noop_resize_cmd);
    let (noop_frame_seq, noop_w, noop_h) = wait_for_acknowledged_frame(&rt, 6);
    assert!(noop_frame_seq > first_frame_seq);
    assert_eq!((noop_w, noop_h), VALID_RESIZE);

    // Second distinct resize exercises drain_before_reallocate + drop-before-allocate SafeImage
    // replacement.
    push_cmd(&rt, r#"{"seq":7,"command":{"type":"0","width":6,"height":4}}"#);
    let (second_frame_seq, second_w, second_h) = wait_for_completed_frame(&rt, 7);
    assert!(second_frame_seq > noop_frame_seq);
    assert_eq!((second_w, second_h), (6, 4));

    rt.request_shutdown();
    coord.join().unwrap();
    w0.join().unwrap();
    w1.join().unwrap();
    w2.join().unwrap();
  });
}

#[test]
fn threaded_coordinator_cancels_active_workers_and_drains_unread_frame_on_shutdown() {
  let rt = WasmRuntime::new(NonZeroU32::new(2).unwrap(), 1);

  thread::scope(|scope| {
    #[cfg(miri)]
    const CANCEL_SETTINGS_CMD: &str =
      r#"{"seq":1,"command":{"type":"4","maxIterations":20000,"strategy":"0","passMask":63}}"#;
    #[cfg(not(miri))]
    const CANCEL_SETTINGS_CMD: &str =
      r#"{"seq":1,"command":{"type":"4","maxIterations":1000000,"strategy":"0","passMask":63}}"#;
    #[cfg(miri)]
    const CANCEL_RESIZE_CMD: &str = r#"{"seq":2,"command":{"type":"0","width":16,"height":16}}"#;
    #[cfg(not(miri))]
    const CANCEL_RESIZE_CMD: &str = r#"{"seq":2,"command":{"type":"0","width":32,"height":32}}"#;

    let coord = scope.spawn(|| rt.run_coordinator_loop());
    let w0 = scope.spawn(|| rt.run_worker_loop(0));
    let w1 = scope.spawn(|| rt.run_worker_loop(1));

    // High-iteration multi-pass render stays in-flight with an unread READY initial frame until
    // shutdown_threaded cancels active workers and drains the slot.
    push_cmd(&rt, CANCEL_SETTINGS_CMD);
    push_cmd(&rt, CANCEL_RESIZE_CMD);

    while rt.frame_slot().can_publish_next_frame() {
      thread::yield_now();
    }

    rt.request_shutdown();
    coord.join().unwrap();
    w0.join().unwrap();
    w1.join().unwrap();
  });

  assert!(
    rt.frame_slot().can_publish_next_frame(),
    "shutdown_threaded must cancel active workers and unpin unread frames"
  );
}

#[test]
fn cooperative_single_thread_slices_yield_preserve_noops_and_flush_held_final_frames_on_ack() {
  let rt = WasmRuntime::new(NonZeroU32::MIN, 1);
  let clock_us = Cell::new(0_u64);
  let tick_clock = || {
    let cur = clock_us.get();
    clock_us.set(cur + 1_000);
    cur
  };

  // Out-of-budget resize (65x32 = 2,080 px > 2,048 px) is rejected cleanly before valid 16x16.
  push_cmd(
    &rt,
    r#"{"seq":1,"command":{"type":"4","maxIterations":16,"strategy":"0","passMask":32}}"#,
  );
  push_cmd(&rt, r#"{"seq":2,"command":{"type":"0","width":65,"height":32}}"#);
  assert_eq!(rt.step_cooperative_slice(1_000, &tick_clock), CooperativeStep::Idle);

  // Single-pass Scanline over 16x16 = 256 pixels -> 4 flush strides of 64 pixels each, forcing
  // multiple cooperative Yield slices under a 1,000 us slice budget.
  push_cmd(&rt, r#"{"seq":3,"command":{"type":"0","width":16,"height":16}}"#);

  let first = rt.step_cooperative_slice(1_000, &tick_clock);
  assert_eq!(first, CooperativeStep::PublishedRunning);
  consume_and_ack_ready_frame(&rt);

  // Mid-render config no-op (seq 4) must NOT discard the in-progress cooperative task.
  push_cmd(
    &rt,
    r#"{"seq":4,"command":{"type":"4","maxIterations":16,"strategy":"0","passMask":32}}"#,
  );
  let after_noop = rt.step_cooperative_slice(1_000, &tick_clock);
  assert!(matches!(after_noop, CooperativeStep::Running | CooperativeStep::PublishedRunning));
  if after_noop == CooperativeStep::PublishedRunning {
    let (ack_seq, _, _, _) = consume_and_ack_ready_frame(&rt);
    assert_eq!(ack_seq, 4);
  }

  // Mid-render Pan + ResetView burst (seq 5..6) preempts and coalesces cleanly.
  push_cmd(&rt, r#"{"seq":5,"command":{"type":"1","dx":0.25,"dy":0.25}}"#);
  push_cmd(&rt, r#"{"seq":6,"command":{"type":"7"}}"#);

  // Consume only the read lock (release_read) WITHOUT acknowledging the first progressive frame so
  // the final compute slice finishes under 1-in-flight rAF back-pressure!
  let first_restart = rt.step_cooperative_slice(1_000, &tick_clock);
  assert_eq!(first_restart, CooperativeStep::PublishedRunning);
  assert!(rt.frame_slot().try_acquire_read());
  let held_frame_seq = rt.frame_slot().header_word(0);
  rt.frame_slot().release_read(rt.doorbell());

  let mut saw_running_under_back_pressure = false;
  for _ in 0..16 {
    let step = rt.step_cooperative_slice(1_000, &tick_clock);
    if step == CooperativeStep::Running {
      saw_running_under_back_pressure = true;
    } else if step == CooperativeStep::Idle {
      break;
    } else {
      panic!("unexpected frame publication while 1-in-flight credit unacknowledged: {step:?}");
    }
  }
  assert!(saw_running_under_back_pressure);
  assert!(!rt.frame_slot().try_acquire_read());

  // Asynchronous rAF paint callback calls ack_cooperative_frame, flushing the held final sharp
  // pass in O(1) without executing another compute slice.
  assert!(rt.ack_cooperative_frame(held_frame_seq));
  let (final_ack, completed, enabled, non_zero_pixels) = consume_and_ack_ready_frame(&rt);
  assert_eq!(final_ack, 6);
  assert_eq!(completed, enabled);
  assert!(non_zero_pixels);
  assert!(!rt.ack_cooperative_frame(held_frame_seq + 1));
  assert_eq!(rt.step_cooperative_slice(1_000, &tick_clock), CooperativeStep::Idle);

  // Held back-pressured frames and queued commands after request_shutdown must be ignored by
  // cooperative entrypoints.
  push_cmd(&rt, r#"{"seq":7,"command":{"type":"1","dx":0.02,"dy":0.02}}"#);
  let pre_shutdown = rt.step_cooperative_slice(1_000, &tick_clock);
  assert_eq!(pre_shutdown, CooperativeStep::PublishedRunning);
  assert!(rt.frame_slot().try_acquire_read());
  let held_shutdown_seq = rt.frame_slot().header_word(0);
  rt.frame_slot().release_read(rt.doorbell());
  while rt.step_cooperative_slice(1_000, &tick_clock) != CooperativeStep::Idle {}
  push_cmd(&rt, r#"{"seq":8,"command":{"type":"0","width":32,"height":8}}"#);
  rt.request_shutdown();
  assert!(!rt.ack_cooperative_frame(held_shutdown_seq));
  assert_eq!(rt.step_cooperative_slice(1_000, &tick_clock), CooperativeStep::Idle);
}

fn wait_for_completed_frame(rt: &WasmRuntime, target_seq: u32) -> (u32, u32, u32) {
  loop {
    if rt.frame_slot().try_acquire_read() {
      let frame_seq = rt.frame_slot().header_word(0);
      let ack_seq = rt.frame_slot().header_word(2);
      let completed = rt.frame_slot().header_word(4);
      let enabled = rt.frame_slot().header_word(5);
      let width = rt.frame_slot().header_word(6);
      let height = rt.frame_slot().header_word(7);
      let all_painted =
        rt.frame_slot().with_pinned_image(|img| img.pixels().all(|px| px != 0)).unwrap_or(false);
      rt.frame_slot().release_read(rt.doorbell());
      rt.frame_slot().record_ack(frame_seq, rt.doorbell());
      if ack_seq == target_seq && completed == enabled && enabled != 0 {
        assert!(all_painted, "completed frame must have painted every pixel");
        return (frame_seq, width, height);
      }
    } else {
      thread::yield_now();
    }
  }
}

fn wait_for_acknowledged_frame(rt: &WasmRuntime, target_seq: u32) -> (u32, u32, u32) {
  loop {
    if rt.frame_slot().try_acquire_read() {
      let frame_seq = rt.frame_slot().header_word(0);
      let ack_seq = rt.frame_slot().header_word(2);
      let width = rt.frame_slot().header_word(6);
      let height = rt.frame_slot().header_word(7);
      rt.frame_slot().release_read(rt.doorbell());
      rt.frame_slot().record_ack(frame_seq, rt.doorbell());
      if ack_seq == target_seq {
        return (frame_seq, width, height);
      }
    } else {
      thread::yield_now();
    }
  }
}

fn consume_and_ack_ready_frame(rt: &WasmRuntime) -> (u32, u32, u32, bool) {
  assert!(rt.frame_slot().try_acquire_read());
  let frame_seq = rt.frame_slot().header_word(0);
  let ack_seq = rt.frame_slot().header_word(2);
  let completed = rt.frame_slot().header_word(4);
  let enabled = rt.frame_slot().header_word(5);
  let has_painted =
    rt.frame_slot().with_pinned_image(|img| img.pixels().any(|px| px != 0)).unwrap_or(false);
  rt.frame_slot().release_read(rt.doorbell());
  rt.frame_slot().record_ack(frame_seq, rt.doorbell());
  (ack_seq, completed, enabled, has_painted)
}
