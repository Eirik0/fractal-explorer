//! Futex-parked Compute Worker mailbox pool (`0` `worker.terminate()` calls; surplus workers sleep
//! at `0%` CPU on per-slot futexes so allocator mutexes can never deadlock).

#![forbid(unsafe_code)]

use std::num::NonZeroU32;
use std::sync::Mutex;

use fractal_engine::render::{FrameWakeLatch, RenderResult, RenderTask, WorkerAssignment};

use crate::futex::FutexWord;

pub(crate) const MAX_WASM_WORKERS: u32 = 64;

const WORKER_IDLE: i32 = 0;
const WORKER_ASSIGNED: i32 = 1;
const WORKER_SHUTDOWN: i32 = 2;

#[derive(Debug)]
struct WorkerSlot {
  futex: FutexWord,
  task: Mutex<Option<RenderTask>>,
  result: Mutex<Option<RenderResult>>,
}

impl WorkerSlot {
  const fn new() -> Self {
    Self { futex: FutexWord::new(WORKER_IDLE), task: Mutex::new(None), result: Mutex::new(None) }
  }
}

#[derive(Debug)]
pub(crate) struct WorkerPool {
  slots: Box<[WorkerSlot]>,
}

impl WorkerPool {
  #[must_use]
  pub(crate) fn new(worker_count: NonZeroU32) -> Self {
    assert!(
      worker_count.get() <= MAX_WASM_WORKERS,
      "worker_count must be clamped to MAX_WASM_WORKERS before constructing WorkerPool"
    );
    let count = worker_count.get() as usize;
    let slots = (0..count).map(|_| WorkerSlot::new()).collect::<Vec<_>>().into_boxed_slice();
    Self { slots }
  }

  #[must_use]
  pub(crate) const fn len(&self) -> usize {
    self.slots.len()
  }

  pub(crate) fn dispatch(&self, assignment: WorkerAssignment) {
    let slot = &self.slots[assignment.worker_id];
    let previous =
      slot.task.lock().expect("worker task mutex not poisoned").replace(assignment.task);
    assert!(previous.is_none(), "dispatched worker slot already held an unconsumed task");
    slot.futex.store_and_wake_one(WORKER_ASSIGNED);
  }

  pub(crate) fn take_completed(&self, worker_id: usize) -> Option<RenderResult> {
    self.slots[worker_id].result.lock().expect("worker result mutex not poisoned").take()
  }

  pub(crate) fn run_worker_loop(
    &self,
    worker_id: usize,
    coordinator_doorbell: &FutexWord,
    wake_latch: &FrameWakeLatch,
  ) {
    let Some(slot) = self.slots.get(worker_id) else {
      return;
    };

    loop {
      let state = slot.futex.load();
      if state == WORKER_SHUTDOWN {
        return;
      }
      if state == WORKER_IDLE {
        slot.futex.wait(WORKER_IDLE, None);
        continue;
      }

      let maybe_task = {
        let mut guard = slot.task.lock().expect("worker task mutex not poisoned");
        let taken = guard.take();
        // Atomically transition `WORKER_ASSIGNED -> WORKER_IDLE` while holding `slot.task` so a
        // concurrent `request_shutdown_all` (`WORKER_SHUTDOWN`) can never be overwritten.
        let _ = slot.futex.transition_if_equal(WORKER_ASSIGNED, WORKER_IDLE);
        drop(guard);
        taken
      };

      if let Some(task) = maybe_task {
        let outcome = task.run_with_wake_latch(wake_latch);
        *slot.result.lock().expect("worker result mutex not poisoned") = Some(outcome);
        coordinator_doorbell.bump_and_wake_one();
      }
    }
  }

  pub(crate) fn request_shutdown_all(&self) {
    for slot in &self.slots {
      slot.futex.store_and_wake_all(WORKER_SHUTDOWN);
    }
  }
}

#[cfg(test)]
#[path = "worker_pool_test.rs"]
mod tests;
