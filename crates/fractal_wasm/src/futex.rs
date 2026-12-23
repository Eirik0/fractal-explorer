//! Cross-target 32-bit futex primitive (`memory.atomic.wait32` / `memory.atomic.notify` on
//! shared-memory `wasm32`, `Mutex` + `Condvar` on native test and Miri targets).

use std::sync::atomic::{AtomicI32, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Condvar, Mutex};
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
use std::time::Duration;

#[cfg_attr(target_arch = "wasm32", repr(transparent))]
#[derive(Debug)]
pub(crate) struct FutexWord {
  value: AtomicI32,
  #[cfg(not(target_arch = "wasm32"))]
  lock: Mutex<()>,
  #[cfg(not(target_arch = "wasm32"))]
  condvar: Condvar,
}

impl FutexWord {
  #[must_use]
  pub(crate) const fn new(initial: i32) -> Self {
    Self {
      value: AtomicI32::new(initial),
      #[cfg(not(target_arch = "wasm32"))]
      lock: Mutex::new(()),
      #[cfg(not(target_arch = "wasm32"))]
      condvar: Condvar::new(),
    }
  }

  #[must_use]
  pub(crate) const fn as_i32_ptr(&self) -> *const i32 {
    self.value.as_ptr()
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  pub(crate) fn transition_if_equal(&self, expected: i32, next: i32) -> bool {
    self.value.compare_exchange(expected, next, Ordering::AcqRel, Ordering::Acquire).is_ok()
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  pub(crate) fn store_and_wake_one(&self, next: i32) {
    self.value.store(next, Ordering::Release);
    self.wake_one();
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  pub(crate) fn store_and_wake_all(&self, next: i32) {
    self.value.store(next, Ordering::Release);
    self.wake_all();
  }

  pub(crate) fn bump_and_wake_one(&self) -> i32 {
    let next = self.value.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    self.wake_one();
    next
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  pub(crate) fn wait(&self, expected: i32, timeout: Option<Duration>) {
    if self.load() != expected {
      return;
    }

    #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
    {
      let timeout_ns = encode_wait_timeout_ns(timeout);
      let ptr = self.value.as_ptr();
      #[expect(
        unsafe_code,
        reason = "AtomicI32 field provides a live 4-byte-aligned shared linear-memory address"
      )]
      // SAFETY:
      // - `ptr` points to `self.value`, an `AtomicI32` aligned to 4 bytes and live for `&self`.
      // - Compiled only under `target_feature = "atomics"` where Wasm linear memory is shared.
      unsafe {
        let _ = core::arch::wasm32::memory_atomic_wait32(ptr, expected, timeout_ns);
      }
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
      let guard = self.lock.lock().expect("futex mutex not poisoned");
      if self.load() == expected {
        if let Some(duration) = timeout {
          let (next_guard, _) =
            self.condvar.wait_timeout(guard, duration).expect("futex condvar wait_timeout");
          drop(next_guard);
        } else {
          let next_guard = self.condvar.wait(guard).expect("futex condvar wait");
          drop(next_guard);
        }
      } else {
        drop(guard);
      }
    }
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  #[must_use]
  pub(crate) fn load(&self) -> i32 {
    self.value.load(Ordering::Acquire)
  }

  fn wake_one(&self) {
    #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
    {
      let ptr = self.value.as_ptr();
      #[expect(
        unsafe_code,
        reason = "AtomicI32 field provides a live 4-byte-aligned shared linear-memory address"
      )]
      // SAFETY:
      // - `ptr` points to `self.value`, an `AtomicI32` aligned to 4 bytes and live for `&self`.
      unsafe {
        let _ = core::arch::wasm32::memory_atomic_notify(ptr, 1);
      }
    }

    #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
    {
      let _ = self.value.load(Ordering::Relaxed);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
      // Acquire and release `self.lock` so a concurrent waiter between its `self.load()` recheck
      // and `self.condvar.wait(guard)` cannot miss `notify_one`.
      drop(self.lock.lock().expect("futex mutex not poisoned"));
      self.condvar.notify_one();
    }
  }

  #[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
  fn wake_all(&self) {
    #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
    {
      let ptr = self.value.as_ptr();
      #[expect(
        unsafe_code,
        reason = "AtomicI32 field provides a live 4-byte-aligned shared linear-memory address"
      )]
      // SAFETY:
      // - `ptr` points to `self.value`, an `AtomicI32` aligned to 4 bytes and live for `&self`.
      unsafe {
        let _ = core::arch::wasm32::memory_atomic_notify(ptr, u32::MAX);
      }
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
      drop(self.lock.lock().expect("futex mutex not poisoned"));
      self.condvar.notify_all();
    }
  }
}

#[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
fn encode_wait_timeout_ns(timeout: Option<Duration>) -> i64 {
  timeout.and_then(|duration| i64::try_from(duration.as_nanos()).ok()).unwrap_or(-1_i64)
}

#[cfg(test)]
#[path = "futex_test.rs"]
mod tests;
