#![forbid(unsafe_code)]

use std::cell::Cell;
use std::thread;

use super::*;

fn push_command(runtime: &WasmRuntime, json: &str) {
  assert!(runtime.command_ring().try_push_bytes(json.as_bytes()));
  runtime.doorbell().bump_and_wake_one();
}

#[test]
fn runtime_enforces_thread_ceiling() {
  let capped_runtime = WasmRuntime::new(NonZeroU32::new(128).unwrap(), 1);
  let init_str = std::str::from_utf8(capped_runtime.server_init_json()).unwrap();
  assert!(init_str.contains(r#""maxThreads":64"#));
}

#[test]
fn threaded_coordinator_coalesces_bursts_rejects_over_budget_resizes_and_reallocates_cleanly() {
  // 1 Wasm page (64 KiB) -> governed budget of 2,048 pixels.
  let max_threads = NonZeroU32::new(3).unwrap();
  let runtime = WasmRuntime::new(max_threads, 1);
  let init_str = std::str::from_utf8(runtime.server_init_json()).unwrap();
  assert!(init_str.contains(r#""maxThreads":3"#));
  assert_eq!(
    runtime.step_cooperative_slice(1_000, &|| 0),
    CooperativeStep::Idle,
    "multi-worker runtime must ignore cooperative single-thread stepping"
  );
  assert!(!runtime.ack_cooperative_frame(1));

  thread::scope(|scope| {
    #[cfg(miri)]
    const VALID_RESIZE: (u32, u32) = (16, 8);
    #[cfg(not(miri))]
    const VALID_RESIZE: (u32, u32) = (64, 32);

    let coord = scope.spawn(|| runtime.run_coordinator_loop());
    let w0 = scope.spawn(|| runtime.run_worker_loop(0));
    let w1 = scope.spawn(|| runtime.run_worker_loop(1));
    let w2 = scope.spawn(|| runtime.run_worker_loop(2));

    // Push a burst: malformed bytes, fast single-pass Scanline settings, an out-of-budget 200x100
    // resize (20,000 px > 2,048 px cap, rejected at boundary without split-brain downscaling), an
    // in-budget resize, a second out-of-budget 65x32 resize (2,080 px > 2,048 px cap) during burst
    // coalescing, and a Pan offset.
    assert!(runtime.command_ring().try_push_bytes(&[0xFF]));
    push_command(
      &runtime,
      r#"{"seq":1,"command":{"type":"4","maxIterations":12,"strategy":"0","passMask":64}}"#,
    );
    push_command(&runtime, r#"{"seq":2,"command":{"type":"0","width":200,"height":100}}"#);
    let valid_resize_command = format!(
      r#"{{"seq":3,"command":{{"type":"0","width":{},"height":{}}}}}"#,
      VALID_RESIZE.0, VALID_RESIZE.1
    );
    push_command(&runtime, &valid_resize_command);
    push_command(&runtime, r#"{"seq":4,"command":{"type":"0","width":65,"height":32}}"#);
    push_command(&runtime, r#"{"seq":5,"command":{"type":"1","pan":{"dx":0.05,"dy":-0.05}}}"#);

    let (first_frame_seq, rendered_width, rendered_height) = wait_for_completed_frame(&runtime, 5);
    assert!(first_frame_seq >= 1);
    assert_eq!((rendered_width, rendered_height), VALID_RESIZE);

    // Spatial/config no-op (resizing to the exact active dimensions) must still advance
    // acknowledged_seq and increment frame_seq without deadlocking.
    let noop_resize_command = format!(
      r#"{{"seq":6,"command":{{"type":"0","width":{},"height":{}}}}}"#,
      VALID_RESIZE.0, VALID_RESIZE.1
    );
    push_command(&runtime, &noop_resize_command);
    let (noop_frame_seq, noop_width, noop_height) = wait_for_acknowledged_frame(&runtime, 6);
    assert!(noop_frame_seq > first_frame_seq);
    assert_eq!((noop_width, noop_height), VALID_RESIZE);

    // Second distinct resize exercises drain_before_reallocate + drop-before-allocate SafeImage
    // replacement.
    push_command(&runtime, r#"{"seq":7,"command":{"type":"0","width":6,"height":4}}"#);
    let (second_frame_seq, second_width, second_height) = wait_for_completed_frame(&runtime, 7);
    assert!(second_frame_seq > noop_frame_seq);
    assert_eq!((second_width, second_height), (6, 4));

    runtime.request_shutdown();
    coord.join().unwrap();
    w0.join().unwrap();
    w1.join().unwrap();
    w2.join().unwrap();
  });
}

#[test]
fn threaded_coordinator_cancels_active_workers_and_drains_unread_frame_on_shutdown() {
  let runtime = WasmRuntime::new(NonZeroU32::new(2).unwrap(), 1);

  thread::scope(|scope| {
    #[cfg(miri)]
    const CANCEL_SETTINGS_COMMAND: &str =
      r#"{"seq":1,"command":{"type":"4","maxIterations":20000,"strategy":"0","passMask":127}}"#;
    #[cfg(not(miri))]
    const CANCEL_SETTINGS_COMMAND: &str =
      r#"{"seq":1,"command":{"type":"4","maxIterations":1000000,"strategy":"0","passMask":127}}"#;
    #[cfg(miri)]
    const CANCEL_RESIZE_COMMAND: &str =
      r#"{"seq":2,"command":{"type":"0","width":16,"height":16}}"#;
    #[cfg(not(miri))]
    const CANCEL_RESIZE_COMMAND: &str =
      r#"{"seq":2,"command":{"type":"0","width":32,"height":32}}"#;

    let coord = scope.spawn(|| runtime.run_coordinator_loop());
    let w0 = scope.spawn(|| runtime.run_worker_loop(0));
    let w1 = scope.spawn(|| runtime.run_worker_loop(1));

    // High-iteration multi-pass render stays in-flight with an unread READY initial frame until
    // shutdown_threaded cancels active workers and drains the slot.
    push_command(&runtime, CANCEL_SETTINGS_COMMAND);
    push_command(&runtime, CANCEL_RESIZE_COMMAND);

    while runtime.frame_slot().can_publish_next_frame() {
      thread::yield_now();
    }

    runtime.request_shutdown();
    coord.join().unwrap();
    w0.join().unwrap();
    w1.join().unwrap();
  });

  assert!(
    runtime.frame_slot().can_publish_next_frame(),
    "shutdown_threaded must cancel active workers and unpin unread frames"
  );
}

#[test]
fn cooperative_single_thread_slices_yield_preserve_noops_and_flush_held_final_frames_on_ack() {
  let runtime = WasmRuntime::new(NonZeroU32::MIN, 1);
  let clock_micros = Cell::new(0_u64);
  let tick_clock = || {
    let current = clock_micros.get();
    clock_micros.set(current + 1_000);
    current
  };

  // Out-of-budget resize (65x32 = 2,080 px > 2,048 px) is rejected cleanly before valid 16x16.
  push_command(
    &runtime,
    r#"{"seq":1,"command":{"type":"4","maxIterations":16,"strategy":"0","passMask":64}}"#,
  );
  push_command(&runtime, r#"{"seq":2,"command":{"type":"0","width":65,"height":32}}"#);
  assert_eq!(runtime.step_cooperative_slice(1_000, &tick_clock), CooperativeStep::Idle);

  // Single-pass Scanline over 16x16 = 256 pixels -> 4 flush strides of 64 pixels each, forcing
  // multiple cooperative Yield slices under a 1,000 us slice budget.
  push_command(&runtime, r#"{"seq":3,"command":{"type":"0","width":16,"height":16}}"#);

  let first = runtime.step_cooperative_slice(1_000, &tick_clock);
  assert_eq!(first, CooperativeStep::PublishedRunning);
  consume_and_ack_ready_frame(&runtime);

  // Mid-render config no-op (seq 4) must NOT discard the in-progress cooperative task.
  push_command(
    &runtime,
    r#"{"seq":4,"command":{"type":"4","maxIterations":16,"strategy":"0","passMask":64}}"#,
  );
  let after_noop = runtime.step_cooperative_slice(1_000, &tick_clock);
  assert!(matches!(after_noop, CooperativeStep::Running | CooperativeStep::PublishedRunning));
  if after_noop == CooperativeStep::PublishedRunning {
    let (ack_seq, _, _, _) = consume_and_ack_ready_frame(&runtime);
    assert_eq!(ack_seq, 4);
  }

  // Mid-render Pan + ResetView burst (seq 5..6) preempts and coalesces cleanly.
  push_command(&runtime, r#"{"seq":5,"command":{"type":"1","pan":{"dx":0.25,"dy":0.25}}}"#);
  push_command(&runtime, r#"{"seq":6,"command":{"type":"7"}}"#);

  // Consume only the read lock (release_read) WITHOUT acknowledging the first progressive frame so
  // the final compute slice finishes under 1-in-flight rAF back-pressure!
  let first_restart = runtime.step_cooperative_slice(1_000, &tick_clock);
  assert_eq!(first_restart, CooperativeStep::PublishedRunning);
  assert!(runtime.frame_slot().try_acquire_read());
  let held_frame_seq = runtime.frame_slot().header_word(0);
  runtime.frame_slot().release_read(runtime.doorbell());

  let mut saw_running_under_back_pressure = false;
  for _ in 0..16 {
    let step = runtime.step_cooperative_slice(1_000, &tick_clock);
    if step == CooperativeStep::Running {
      saw_running_under_back_pressure = true;
    } else if step == CooperativeStep::Idle {
      break;
    } else {
      panic!("unexpected frame publication while 1-in-flight credit unacknowledged: {step:?}");
    }
  }
  assert!(saw_running_under_back_pressure);
  assert!(!runtime.frame_slot().try_acquire_read());

  // Asynchronous rAF paint callback calls ack_cooperative_frame, flushing the held final sharp
  // pass in O(1) without executing another compute slice.
  assert!(runtime.ack_cooperative_frame(held_frame_seq));
  let (final_ack, completed, enabled, non_zero_pixels) = consume_and_ack_ready_frame(&runtime);
  assert_eq!(final_ack, 6);
  assert_eq!(completed, enabled);
  assert!(non_zero_pixels);
  assert!(!runtime.ack_cooperative_frame(held_frame_seq + 1));
  assert_eq!(runtime.step_cooperative_slice(1_000, &tick_clock), CooperativeStep::Idle);

  // Held back-pressured frames and queued commands after request_shutdown must be ignored by
  // cooperative entrypoints.
  push_command(&runtime, r#"{"seq":7,"command":{"type":"1","pan":{"dx":0.02,"dy":0.02}}}"#);
  let pre_shutdown = runtime.step_cooperative_slice(1_000, &tick_clock);
  assert_eq!(pre_shutdown, CooperativeStep::PublishedRunning);
  assert!(runtime.frame_slot().try_acquire_read());
  let held_shutdown_seq = runtime.frame_slot().header_word(0);
  runtime.frame_slot().release_read(runtime.doorbell());
  while runtime.step_cooperative_slice(1_000, &tick_clock) != CooperativeStep::Idle {}
  push_command(&runtime, r#"{"seq":8,"command":{"type":"0","width":32,"height":8}}"#);
  runtime.request_shutdown();
  assert!(!runtime.ack_cooperative_frame(held_shutdown_seq));
  assert_eq!(runtime.step_cooperative_slice(1_000, &tick_clock), CooperativeStep::Idle);
}

#[test]
fn cooperative_single_thread_advances_across_both_stages_within_one_slice() {
  let runtime = WasmRuntime::new(NonZeroU32::MIN, 1);
  // 4x4 with 1x + 4x (passMask = 192) finishes both Tier 1 and Tier 2 in one generous slice.
  push_command(
    &runtime,
    r#"{"seq":1,"command":{"type":"4","maxIterations":8,"strategy":"0","passMask":192}}"#,
  );
  push_command(&runtime, r#"{"seq":2,"command":{"type":"0","width":4,"height":4}}"#);

  let step = runtime.step_cooperative_slice(100_000, &|| 0);
  assert_eq!(step, CooperativeStep::PublishedIdle);
  let (ack_seq, completed, enabled, has_painted) = consume_and_ack_ready_frame(&runtime);
  assert_eq!(ack_seq, 2);
  assert_eq!(completed, 192);
  assert_eq!(enabled, 192);
  assert!(has_painted);

  // When the slice deadline expires right as Tier 1 completes, Tier 2 waits for the next slice.
  let budgeted = WasmRuntime::new(NonZeroU32::MIN, 1);
  let ticks = Cell::new(0_u64);
  let advancing_clock = || {
    let current = ticks.get();
    ticks.set(current + 1_000);
    current
  };
  push_command(
    &budgeted,
    r#"{"seq":1,"command":{"type":"4","maxIterations":8,"strategy":"0","passMask":192}}"#,
  );
  push_command(&budgeted, r#"{"seq":2,"command":{"type":"0","width":2,"height":2}}"#);
  let stage1_only = budgeted.step_cooperative_slice(1_000, &advancing_clock);
  assert_eq!(stage1_only, CooperativeStep::PublishedRunning);
  let (_, stage1_completed, stage1_enabled, _) = consume_and_ack_ready_frame(&budgeted);
  assert_eq!(stage1_completed, 64);
  assert_eq!(stage1_enabled, 192);

  // Diagonal pan on a 1-thread runtime decomposes into multiple exposed strips across Stage A and
  // Stage B; with generous time budget all exposed strips finish in a single cooperative slice.
  let pan_runtime = WasmRuntime::new(NonZeroU32::MIN, 4);
  push_command(
    &pan_runtime,
    r#"{"seq":1,"command":{"type":"4","maxIterations":8,"strategy":"0","passMask":65}}"#,
  );
  push_command(&pan_runtime, r#"{"seq":2,"command":{"type":"0","width":128,"height":64}}"#);
  assert_eq!(pan_runtime.step_cooperative_slice(100_000, &|| 0), CooperativeStep::PublishedIdle);
  let _ = consume_and_ack_ready_frame(&pan_runtime);

  push_command(&pan_runtime, r#"{"seq":3,"command":{"type":"1","pan":{"dx":16,"dy":16}}}"#);
  assert_eq!(pan_runtime.step_cooperative_slice(100_000, &|| 0), CooperativeStep::PublishedIdle);
  let (pan_ack, pan_completed, pan_enabled, pan_painted) =
    consume_and_ack_ready_frame(&pan_runtime);
  assert_eq!((pan_ack, pan_completed, pan_enabled), (3, 65, 65));
  assert!(pan_painted);
}

#[test]
fn publish_frame_and_arm_wake_tracks_active_and_published_states() {
  let runtime = WasmRuntime::new(NonZeroU32::new(2).unwrap(), 1);

  // Idle (`published = false, active = false`) must disarm `wake_latch`.
  runtime.publish_frame_and_arm_wake();
  let idle_doorbell = runtime.doorbell().load();
  runtime.wake_latch.trigger();
  assert_eq!(runtime.doorbell().load(), idle_doorbell);

  // Active with no ready frame (`published = false, active = true`) must keep `wake_latch` armed.
  let assignments = {
    let mut engine = runtime.engine.lock().expect("engine mutex not poisoned");
    let mut config = engine.config.clone();
    config.set_thread_count(NonZeroU32::new(2).unwrap());
    config.passes = fractal_engine::render::PassMask::try_new(1 << 6).unwrap();
    let BeginCommand::Drain { batch: config_batch } =
      engine.coordinator.begin_command(1, RenderCommand::SetConfig { config })
    else {
      panic!("config change must drain");
    };
    let EngineState { coordinator, frame_state, .. } = &mut *engine;
    assert!(coordinator.finish_batch(config_batch, frame_state).is_empty());

    let size = Size::new(16, 16);
    engine.expected_size = Some(size);
    let BeginCommand::Drain { batch } =
      engine.coordinator.begin_command(2, RenderCommand::SetSize { size })
    else {
      panic!("initial resize must drain");
    };
    let EngineState { coordinator, frame_state, .. } = &mut *engine;
    let tasks = coordinator.finish_batch(batch, frame_state);
    drop(engine);
    tasks
  };
  assert_eq!(assignments.len(), 2);

  runtime.publish_frame_and_arm_wake();
  let active_pending_doorbell = runtime.doorbell().load();
  runtime.wake_latch.trigger();
  assert_eq!(runtime.doorbell().load(), active_pending_doorbell + 1);

  // Active with a newly published frame (`published = true, active = true`) must disarm
  // `wake_latch`.
  let mut iter = assignments.into_iter();
  let first = iter.next().expect("worker 0 assignment");
  let _second = iter.next().expect("worker 1 assignment");
  let _result = first.task.run();

  runtime.publish_frame_and_arm_wake();
  assert!(!runtime.frame_slot().can_publish_next_frame());
  let published_doorbell = runtime.doorbell().load();
  runtime.wake_latch.trigger();
  assert_eq!(runtime.doorbell().load(), published_doorbell);
}

fn wait_for_completed_frame(runtime: &WasmRuntime, target_seq: u32) -> (u32, u32, u32) {
  loop {
    if runtime.frame_slot().try_acquire_read() {
      let frame_seq = runtime.frame_slot().header_word(0);
      let ack_seq = runtime.frame_slot().header_word(2);
      let completed = runtime.frame_slot().header_word(4);
      let enabled = runtime.frame_slot().header_word(5);
      let width = runtime.frame_slot().header_word(6);
      let height = runtime.frame_slot().header_word(7);
      let all_painted = runtime
        .frame_slot()
        .with_pinned_image(|image| image.pixels().all(|px| px != 0))
        .unwrap_or(false);
      runtime.frame_slot().release_read(runtime.doorbell());
      runtime.frame_slot().record_ack(frame_seq, runtime.doorbell());
      if ack_seq == target_seq && completed == enabled && enabled != 0 {
        assert!(all_painted, "completed frame must have painted every pixel");
        return (frame_seq, width, height);
      }
    } else {
      thread::yield_now();
    }
  }
}

fn wait_for_acknowledged_frame(runtime: &WasmRuntime, target_seq: u32) -> (u32, u32, u32) {
  loop {
    if runtime.frame_slot().try_acquire_read() {
      let frame_seq = runtime.frame_slot().header_word(0);
      let ack_seq = runtime.frame_slot().header_word(2);
      let width = runtime.frame_slot().header_word(6);
      let height = runtime.frame_slot().header_word(7);
      runtime.frame_slot().release_read(runtime.doorbell());
      runtime.frame_slot().record_ack(frame_seq, runtime.doorbell());
      if ack_seq == target_seq {
        return (frame_seq, width, height);
      }
    } else {
      thread::yield_now();
    }
  }
}

fn consume_and_ack_ready_frame(runtime: &WasmRuntime) -> (u32, u32, u32, bool) {
  assert!(runtime.frame_slot().try_acquire_read());
  let frame_seq = runtime.frame_slot().header_word(0);
  let ack_seq = runtime.frame_slot().header_word(2);
  let completed = runtime.frame_slot().header_word(4);
  let enabled = runtime.frame_slot().header_word(5);
  let has_painted = runtime
    .frame_slot()
    .with_pinned_image(|image| image.pixels().any(|px| px != 0))
    .unwrap_or(false);
  runtime.frame_slot().release_read(runtime.doorbell());
  runtime.frame_slot().record_ack(frame_seq, runtime.doorbell());
  (ack_seq, completed, enabled, has_painted)
}
