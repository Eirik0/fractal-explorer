//! Shared-memory multi-worker Coordinator and single-threaded cooperative `YieldBudget` host for
//! `fractal_engine`.

#![forbid(unsafe_code)]

use std::num::NonZeroU32;
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fractal_core::Size;
use fractal_engine::render::{
  BeginCommand,
  FrameCursor,
  FrameState,
  PendingBatch,
  RenderCommand,
  RenderConfig,
  RenderCoordinator,
};
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
use fractal_engine::render::{FrameWakeLatch, WorkerAssignment};
#[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
use fractal_engine::render::{RenderResult, RenderTask, YieldBudget};
use fractal_state::frame_codec::next_frame_seq;
use fractal_state::wire::{ClientCommand, ServerMessage, encode_server_message};

#[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
use crate::abi::{
  COOP_STEP_IDLE,
  COOP_STEP_PUBLISHED_BIT,
  COOP_STEP_PUBLISHED_RUNNING,
  COOP_STEP_RUNNING_BIT,
};
use crate::command_ring::{CommandPop, CommandRing};
use crate::frame_slot::SharedFrameSlot;
use crate::futex::FutexWord;
use crate::governor::governed_max_pixels;
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
use crate::worker_pool::{MAX_WASM_WORKERS, WorkerPool};

#[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
const MAX_COOP_TASKS_PER_SLICE: usize = 12;

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
const _: () = {
  assert!(MAX_WASM_WORKERS <= u16::MAX as u32);
};

/// 2-bit cooperative slice outcome (`bit 0`: frame published into `SharedFrameSlot`; `bit 1`:
/// active render work remains).
#[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CooperativeStep {
  Idle = COOP_STEP_IDLE,
  PublishedIdle = COOP_STEP_PUBLISHED_BIT,
  Running = COOP_STEP_RUNNING_BIT,
  PublishedRunning = COOP_STEP_PUBLISHED_RUNNING,
}

#[derive(Debug)]
struct EngineState {
  config: RenderConfig,
  coordinator: RenderCoordinator,
  frame_state: FrameState,
  frame_cursor: FrameCursor,
  expected_size: Option<Size<u32>>,
  sent_frame_seq: u32,
  command_scratch: Vec<u8>,
  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  cooperative_task: Option<RenderTask>,
}

#[derive(Debug)]
pub(crate) struct WasmRuntime {
  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  max_threads: NonZeroU32,
  max_pixels: u64,
  server_init_json: Box<[u8]>,
  doorbell: Arc<FutexWord>,
  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  wake_latch: FrameWakeLatch,
  command_ring: CommandRing,
  frame_slot: SharedFrameSlot,
  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  worker_pool: WorkerPool,
  shutdown_requested: AtomicBool,
  engine: Mutex<EngineState>,
}

impl WasmRuntime {
  #[must_use]
  pub(crate) fn new(max_threads: NonZeroU32, max_pages: u32) -> Self {
    let clamped_threads = effective_max_threads(max_threads);
    let max_pixels = governed_max_pixels(max_pages);
    let initial_config = RenderConfig::new(clamped_threads);
    let server_init_json = encode_server_message(&ServerMessage::from(initial_config.clone()))
      .into_boxed_str()
      .into_boxed_bytes();
    let coordinator = RenderCoordinator::new(initial_config.clone());
    let doorbell = Arc::new(FutexWord::new(0));
    #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
    let wake_latch = {
      let wake_doorbell = Arc::clone(&doorbell);
      FrameWakeLatch::new(move || {
        let _ = wake_doorbell.bump_and_wake_one();
      })
    };

    Self {
      #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
      max_threads: clamped_threads,
      max_pixels,
      server_init_json,
      doorbell,
      #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
      wake_latch,
      command_ring: CommandRing::new(),
      frame_slot: SharedFrameSlot::new(),
      #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
      worker_pool: WorkerPool::new(clamped_threads),
      shutdown_requested: AtomicBool::new(false),
      engine: Mutex::new(EngineState {
        config: initial_config,
        coordinator,
        frame_state: FrameState::new(),
        frame_cursor: FrameCursor::new(),
        expected_size: None,
        sent_frame_seq: 0,
        command_scratch: Vec::new(),
        #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
        cooperative_task: None,
      }),
    }
  }

  #[must_use]
  pub(crate) const fn server_init_json(&self) -> &[u8] {
    &self.server_init_json
  }

  #[must_use]
  pub(crate) fn doorbell(&self) -> &FutexWord {
    &self.doorbell
  }

  #[must_use]
  pub(crate) const fn command_ring(&self) -> &CommandRing {
    &self.command_ring
  }

  #[must_use]
  pub(crate) const fn frame_slot(&self) -> &SharedFrameSlot {
    &self.frame_slot
  }

  /// Blocking multi-worker Coordinator loop executed on the dedicated Coordinator Web Worker.
  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  pub(crate) fn run_coordinator_loop(&self) {
    loop {
      let observed = self.doorbell.load();
      self.frame_slot.reclaim_pin_if_empty();

      if self.shutdown_requested.load(Ordering::Acquire) {
        self.shutdown_threaded();
        return;
      }

      for assignment in self.reap_completed_workers_threaded() {
        self.worker_pool.dispatch(assignment);
      }

      if self.drain_commands_threaded().is_break() {
        self.shutdown_threaded();
        return;
      }

      self.publish_frame_and_arm_wake();
      if self.shutdown_requested.load(Ordering::Acquire) {
        self.shutdown_threaded();
        return;
      }
      self.doorbell.wait(observed, None);
    }
  }

  /// Blocking Compute Worker loop executed on each pooled Compute Web Worker.
  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  pub(crate) fn run_worker_loop(&self, worker_id: usize) {
    self.worker_pool.run_worker_loop(worker_id, &self.doorbell, &self.wake_latch);
  }

  /// Non-blocking single-threaded cooperative slice executed under `YieldBudget`.
  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  pub(crate) fn step_cooperative_slice(
    &self,
    budget_micros: u32,
    now_micros: &dyn Fn() -> u64,
  ) -> CooperativeStep {
    if self.max_threads.get() != 1 || self.shutdown_requested.load(Ordering::Acquire) {
      return CooperativeStep::Idle;
    }

    self.frame_slot.reclaim_pin_if_empty();
    let mut engine = self.engine.lock().expect("engine mutex not poisoned");
    self.drain_commands_cooperative(&mut engine);

    if engine.cooperative_task.is_some() {
      let clamped_budget = u64::from(budget_micros.max(1));
      let deadline_micros = now_micros().saturating_add(clamped_budget);
      for _ in 0..MAX_COOP_TASKS_PER_SLICE {
        let Some(task) = engine.cooperative_task.take() else {
          break;
        };
        let result = task.run_with_budget(YieldBudget::new(deadline_micros, now_micros));
        let stage_completed = matches!(result, RenderResult::Complete);
        let state = &mut *engine;
        let mut assignments = state.coordinator.complete_worker(0, result, &mut state.frame_state);
        if let Some(assignment) = assignments.pop() {
          debug_assert_eq!(assignment.worker_id, 0, "cooperative runtime uses worker slot 0");
          engine.cooperative_task = Some(assignment.task);
        }
        if !stage_completed || now_micros() >= deadline_micros {
          break;
        }
      }
    }

    let published = self.try_publish_frame_locked(&mut engine);
    let running = engine.cooperative_task.is_some();
    drop(engine);

    match (published, running) {
      (false, false) => CooperativeStep::Idle,
      (true, false) => CooperativeStep::PublishedIdle,
      (false, true) => CooperativeStep::Running,
      (true, true) => CooperativeStep::PublishedRunning,
    }
  }

  /// Records a single-threaded `rAF` frame acknowledgment and flushes any held final, progressive,
  /// or no-op-ack frame into `SharedFrameSlot` in `O(1)` without executing compute work.
  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  pub(crate) fn ack_cooperative_frame(&self, acked_seq: u32) -> bool {
    if self.max_threads.get() != 1 || self.shutdown_requested.load(Ordering::Acquire) {
      return false;
    }
    self.frame_slot.reclaim_pin_if_empty();
    self.frame_slot.record_ack(acked_seq, &self.doorbell);
    let mut engine = self.engine.lock().expect("engine mutex not poisoned");
    self.try_publish_frame_locked(&mut engine)
  }

  /// Requests graceful shutdown of the Coordinator and all parked Compute Workers (`0`
  /// `worker.terminate()` calls).
  pub(crate) fn request_shutdown(&self) {
    self.shutdown_requested.store(true, Ordering::Release);
    #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
    self.worker_pool.request_shutdown_all();
    self.doorbell.bump_and_wake_one();
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  fn reap_completed_workers_threaded(&self) -> Vec<WorkerAssignment> {
    let mut engine = self.engine.lock().expect("engine mutex not poisoned");
    let state = &mut *engine;
    let mut dispatches = Vec::new();
    for worker_id in 0..self.worker_pool.len() {
      if let Some(result) = self.worker_pool.take_completed(worker_id) {
        let next = state.coordinator.complete_worker(worker_id, result, &mut state.frame_state);
        dispatches.extend(next);
      }
    }
    drop(engine);
    dispatches
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  fn drain_commands_threaded(&self) -> ControlFlow<()> {
    loop {
      if self.shutdown_requested.load(Ordering::Acquire) {
        return ControlFlow::Break(());
      }

      let pending_batch = {
        let mut engine = self.engine.lock().expect("engine mutex not poisoned");
        let mut scratch = std::mem::take(&mut engine.command_scratch);
        let pop = self.command_ring.pop_next(&mut scratch);
        engine.command_scratch = scratch;

        match pop {
          CommandPop::Empty => return ControlFlow::Continue(()),
          CommandPop::RejectedInvalid => None,
          CommandPop::Command { sequenced } => {
            if let Some(render_command) = self.lower_client_command(&mut engine, sequenced.command)
            {
              match engine.coordinator.begin_command(sequenced.seq, render_command) {
                BeginCommand::AcknowledgeNoOp { seq } => {
                  engine.frame_state.acknowledge_seq(seq);
                  None
                }
                BeginCommand::Drain { batch } => Some(batch),
              }
            } else {
              None
            }
          }
        }
      };

      if let Some(batch) = pending_batch {
        self.drain_and_finish_threaded(batch)?;
      }
    }
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  fn drain_and_finish_threaded(&self, mut batch: PendingBatch) -> ControlFlow<()> {
    loop {
      let observed = self.doorbell.load();
      if self.shutdown_requested.load(Ordering::Acquire) {
        return ControlFlow::Break(());
      }

      let all_available = {
        let mut engine = self.engine.lock().expect("engine mutex not poisoned");
        for worker_id in 0..self.worker_pool.len() {
          if self.worker_pool.take_completed(worker_id).is_some() {
            engine.coordinator.reclaim_worker(worker_id);
          }
        }
        self.coalesce_queued_commands_locked(&mut engine, &mut batch);
        engine.coordinator.is_all_workers_available()
      };

      if all_available {
        break;
      }
      self.doorbell.wait(observed, None);
    }

    let cancelled_ready = self.frame_slot.drain_before_reallocate(&self.doorbell);

    let assignments = {
      let mut engine = self.engine.lock().expect("engine mutex not poisoned");
      if cancelled_ready {
        engine.frame_state.rollback_last_publish();
      }
      self.coalesce_queued_commands_locked(&mut engine, &mut batch);
      let state = &mut *engine;
      let next = state.coordinator.finish_batch(batch, &mut state.frame_state);
      drop(engine);
      next
    };

    for assignment in assignments {
      self.worker_pool.dispatch(assignment);
    }
    ControlFlow::Continue(())
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  fn publish_frame_and_arm_wake(&self) {
    if !self.frame_slot.can_publish_next_frame() {
      self.wake_latch.disarm();
      return;
    }
    let mut engine = self.engine.lock().expect("engine mutex not poisoned");
    let Some(expected_size) = engine.expected_size else {
      self.wake_latch.disarm();
      return;
    };
    let state = &mut *engine;
    let frame =
      state.frame_cursor.poll_with_wake(&mut state.frame_state, expected_size, &self.wake_latch);
    let next_seq = frame.as_ref().map(|_| {
      let seq = next_frame_seq(engine.sent_frame_seq);
      engine.sent_frame_seq = seq;
      seq
    });
    drop(engine);
    if let (Some(seq), Some(frame)) = (next_seq, frame) {
      self.frame_slot.publish(seq, frame);
    }
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  fn shutdown_threaded(&self) {
    {
      let engine = self.engine.lock().expect("engine mutex not poisoned");
      engine.coordinator.cancel_active_workers();
    }
    self.worker_pool.request_shutdown_all();
    let _ = self.frame_slot.drain_before_reallocate(&self.doorbell);
  }

  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  fn drain_commands_cooperative(&self, engine: &mut EngineState) {
    loop {
      let mut scratch = std::mem::take(&mut engine.command_scratch);
      let pop = self.command_ring.pop_next(&mut scratch);
      engine.command_scratch = scratch;

      match pop {
        CommandPop::Empty => break,
        CommandPop::RejectedInvalid => {}
        CommandPop::Command { sequenced } => {
          let Some(render_command) = self.lower_client_command(engine, sequenced.command) else {
            continue;
          };
          match engine.coordinator.begin_command(sequenced.seq, render_command) {
            BeginCommand::AcknowledgeNoOp { seq } => {
              engine.frame_state.acknowledge_seq(seq);
            }
            BeginCommand::Drain { mut batch } => {
              if engine.cooperative_task.take().is_some() {
                engine.coordinator.reclaim_worker(0);
              }
              self.coalesce_queued_commands_locked(engine, &mut batch);
              if self.frame_slot.drain_before_reallocate(&self.doorbell) {
                engine.frame_state.rollback_last_publish();
              }
              let mut assignments = engine.coordinator.finish_batch(batch, &mut engine.frame_state);
              if let Some(assignment) = assignments.pop() {
                debug_assert_eq!(assignment.worker_id, 0, "cooperative runtime uses worker slot 0");
                engine.cooperative_task = Some(assignment.task);
              }
              break;
            }
          }
        }
      }
    }
  }

  fn coalesce_queued_commands_locked(&self, engine: &mut EngineState, batch: &mut PendingBatch) {
    loop {
      let mut scratch = std::mem::take(&mut engine.command_scratch);
      let pop = self.command_ring.pop_next(&mut scratch);
      engine.command_scratch = scratch;
      match pop {
        CommandPop::Empty => break,
        CommandPop::RejectedInvalid => {}
        CommandPop::Command { sequenced } => {
          if let Some(render_command) = self.lower_client_command(engine, sequenced.command) {
            engine.coordinator.apply_queued_command(batch, sequenced.seq, render_command);
          }
        }
      }
    }
  }

  fn lower_client_command(
    &self,
    engine: &mut EngineState,
    command: ClientCommand,
  ) -> Option<RenderCommand> {
    if let ClientCommand::Resize { size } = command {
      if size.area() > self.max_pixels {
        return None;
      }
      engine.expected_size = Some(size);
    }
    Some(command.into_render_command(&mut engine.config))
  }

  #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
  fn try_publish_frame_locked(&self, engine: &mut EngineState) -> bool {
    if !self.frame_slot.can_publish_next_frame() {
      return false;
    }
    let Some(expected_size) = engine.expected_size else {
      return false;
    };
    let Some(frame) = engine.frame_cursor.poll(&mut engine.frame_state, expected_size) else {
      return false;
    };
    let next_seq = next_frame_seq(engine.sent_frame_seq);
    engine.sent_frame_seq = next_seq;
    self.frame_slot.publish(next_seq, frame);
    true
  }
}

#[cfg_attr(
  all(target_arch = "wasm32", not(target_feature = "atomics")),
  expect(
    clippy::missing_const_for_fn,
    reason = "non-single-thread targets clamp requested threads with Ord::min"
  )
)]
fn effective_max_threads(requested: NonZeroU32) -> NonZeroU32 {
  #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
  {
    let _ = requested;
    NonZeroU32::MIN
  }
  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  {
    NonZeroU32::new(requested.get().min(MAX_WASM_WORKERS))
      .expect("MAX_WASM_WORKERS >= 1 guarantees non-zero thread ceiling")
  }
}

#[cfg(test)]
#[path = "runtime_test.rs"]
mod tests;
