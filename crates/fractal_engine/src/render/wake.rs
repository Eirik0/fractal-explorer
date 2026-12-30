use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering, fence};

/// 1-bit edge-triggered wake latch injected by runtime hosts so workers wake a parked frame
/// consumer immediately on tile flush or pass transition without polling timers or wake storms.
///
/// `proof-ref: concurrency_01#edge-triggered-frame-wake-latch-dekker-ordering`
pub struct FrameWakeLatch {
  armed: AtomicBool,
  callback: Box<dyn Fn() + Send + Sync>,
}

impl FrameWakeLatch {
  #[must_use]
  pub fn new(callback: impl Fn() + Send + Sync + 'static) -> Self {
    Self { armed: AtomicBool::new(false), callback: Box::new(callback) }
  }

  /// Arms the latch (`Release` store + `SeqCst` fence) strictly after host waiter registration and
  /// strictly before the consumer polls dirty tiles or pass state, so host registration
  /// synchronizes-with a winning worker's `AcqRel` swap and no concurrent worker flush can go
  /// unseen without waking the consumer.
  #[inline]
  pub fn arm(&self) {
    self.armed.store(true, Ordering::Release);
    fence(Ordering::SeqCst);
  }

  /// Disarms the latch once the consumer receives a frame or observes an idle renderer.
  #[inline]
  pub fn disarm(&self) {
    self.armed.store(false, Ordering::Relaxed);
  }

  /// Invokes the host wake callback at most once per armed edge after a worker publishes dirty
  /// tiles or advances its pass (`SeqCst` fence + `Relaxed` fast path + single `AcqRel` winner).
  #[inline]
  pub fn trigger(&self) {
    fence(Ordering::SeqCst);
    if self.armed.load(Ordering::Relaxed) && self.armed.swap(false, Ordering::AcqRel) {
      (self.callback)();
    }
  }
}

impl fmt::Debug for FrameWakeLatch {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("FrameWakeLatch")
      .field("armed", &self.armed.load(Ordering::Relaxed))
      .finish_non_exhaustive()
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<FrameWakeLatch>();
};

#[cfg(test)]
#[path = "wake_test.rs"]
mod tests;
