use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use crate::geometry::Point;

const NO_PIXEL: u64 = u64::MAX;
const RUNNING_COARSE_LOCKED: u8 = 0;
const RUNNING_FINE_READY: u8 = 1;
const RUNNING_SPLIT_WHEN_FINE: u8 = 2;
const INTERRUPT_SPLIT: u8 = 3;
const INTERRUPT_CANCEL: u8 = 4;
const INTERRUPT_YIELD: u8 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interrupt {
  Cancel,
  Split,
  Yield,
}

/// Single-load split classification ordered so ready tasks (`Ready`) outrank coarse-locked tasks
/// (`CoarseLocked`) awaiting `step == 1`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SplitEligibility {
  CoarseLocked,
  Ready,
}

#[derive(Debug)]
pub struct TaskControl {
  state: AtomicU8,
  current_pass: AtomicU8,
  samples_remaining: AtomicU64,
  current_pixel: AtomicU64,
}

impl TaskControl {
  #[must_use]
  pub const fn new(samples_remaining: u64, initial_pass: u8, can_split: bool) -> Self {
    let initial_state = if can_split { RUNNING_FINE_READY } else { RUNNING_COARSE_LOCKED };
    Self {
      state: AtomicU8::new(initial_state),
      current_pass: AtomicU8::new(initial_pass),
      samples_remaining: AtomicU64::new(samples_remaining),
      current_pixel: AtomicU64::new(NO_PIXEL),
    }
  }

  #[must_use]
  #[inline]
  pub fn is_interrupted(&self) -> bool {
    self.state.load(Ordering::Relaxed) >= INTERRUPT_SPLIT
  }

  /// Checks whether this task has been interrupted.
  ///
  /// # Errors
  ///
  /// Returns the active [`Interrupt`] reason when split, cancel, or yield has been requested.
  #[inline]
  pub fn check_interrupt(&self) -> Result<(), Interrupt> {
    match self.state.load(Ordering::Relaxed) {
      RUNNING_COARSE_LOCKED | RUNNING_FINE_READY | RUNNING_SPLIT_WHEN_FINE => Ok(()),
      INTERRUPT_SPLIT => Err(Interrupt::Split),
      INTERRUPT_CANCEL => Err(Interrupt::Cancel),
      INTERRUPT_YIELD => Err(Interrupt::Yield),
      _ => unreachable!("task control state only stores known variants"),
    }
  }

  /// Classifies a non-interrupted, non-splitting task above `min_samples` in a single atomic load
  /// so concurrent `enable_split()` transitions cannot fall between separate ready and coarse
  /// scans.
  ///
  /// `proof-ref: concurrency_01#deferred-split-when-fine-handoff`
  #[must_use]
  pub fn split_eligibility(&self, min_samples: u64) -> Option<SplitEligibility> {
    let eligibility = match self.state.load(Ordering::Relaxed) {
      RUNNING_FINE_READY => SplitEligibility::Ready,
      RUNNING_COARSE_LOCKED => SplitEligibility::CoarseLocked,
      _ => return None,
    };
    (self.samples_remaining() > min_samples).then_some(eligibility)
  }

  /// Arms a deferred split on a coarse-locked task so it interrupts itself with
  /// [`Interrupt::Split`] immediately upon entering `step == 1` (`enable_split`), or promotes
  /// directly to [`Interrupt::Split`] if the worker already reached `step == 1`.
  ///
  /// `proof-ref: concurrency_01#deferred-split-when-fine-handoff`
  pub fn arm_split_when_fine(&self) {
    let mut current = self.state.load(Ordering::Relaxed);
    loop {
      let next = match current {
        RUNNING_COARSE_LOCKED => RUNNING_SPLIT_WHEN_FINE,
        RUNNING_FINE_READY => INTERRUPT_SPLIT,
        _ => return,
      };
      match self.state.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => return,
        Err(observed) => current = observed,
      }
    }
  }

  /// Marks a previously indivisible coarse sub-view eligible to split once it advances to a
  /// `step == 1` pass with more than one pixel, promoting a deferred `SplitWhenFine` reservation
  /// directly to [`Interrupt::Split`] in one atomic transition without overriding
  /// [`Interrupt::Cancel`].
  ///
  /// `proof-ref: concurrency_01#deferred-split-when-fine-handoff`
  #[inline]
  pub fn enable_split(&self) {
    let mut current = self.state.load(Ordering::Relaxed);
    loop {
      let next = match current {
        RUNNING_COARSE_LOCKED => RUNNING_FINE_READY,
        RUNNING_SPLIT_WHEN_FINE => INTERRUPT_SPLIT,
        _ => return,
      };
      match self.state.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => return,
        Err(observed) => current = observed,
      }
    }
  }

  #[must_use]
  #[inline]
  pub fn samples_remaining(&self) -> u64 {
    self.samples_remaining.load(Ordering::Acquire)
  }

  #[inline]
  pub fn set_samples_remaining(&self, remaining: u64) {
    self.samples_remaining.store(remaining, Ordering::Release);
  }

  #[must_use]
  #[inline]
  pub fn current_pass(&self) -> u8 {
    self.current_pass.load(Ordering::Acquire)
  }

  #[inline]
  pub fn set_current_pass(&self, pass_index: u8) {
    self.current_pass.store(pass_index, Ordering::Release);
  }

  /// Returns `true` when either an immediate split or a deferred `SplitWhenFine` reservation holds
  /// an idle worker slot for this task.
  ///
  /// `proof-ref: concurrency_01#deferred-split-when-fine-handoff`
  #[must_use]
  pub fn has_pending_split(&self) -> bool {
    matches!(self.state.load(Ordering::Relaxed), RUNNING_SPLIT_WHEN_FINE | INTERRUPT_SPLIT)
  }

  pub fn request_split(&self) {
    let mut current = self.state.load(Ordering::Relaxed);
    loop {
      if current == INTERRUPT_CANCEL {
        return;
      }
      match self.state.compare_exchange_weak(
        current,
        INTERRUPT_SPLIT,
        Ordering::Relaxed,
        Ordering::Relaxed,
      ) {
        Ok(_) => return,
        Err(observed) => current = observed,
      }
    }
  }

  pub fn request_cancel(&self) {
    self.state.store(INTERRUPT_CANCEL, Ordering::Relaxed);
  }

  /// Requests a cooperative time-slice yield across any non-interrupted running state without
  /// overriding [`Interrupt::Split`] or [`Interrupt::Cancel`], guaranteeing `is_interrupted()` on
  /// return.
  ///
  /// `proof-ref: concurrency_01#cooperative-time-slice-monotonic-progress`
  #[inline]
  pub fn request_yield(&self) {
    let mut current = self.state.load(Ordering::Relaxed);
    loop {
      if current >= INTERRUPT_SPLIT {
        return;
      }
      match self.state.compare_exchange_weak(
        current,
        INTERRUPT_YIELD,
        Ordering::Relaxed,
        Ordering::Relaxed,
      ) {
        Ok(_) => return,
        Err(observed) => current = observed,
      }
    }
  }

  #[inline]
  pub fn set_current_pixel(&self, pixel: Point<u32>) {
    let packed = (u64::from(pixel.x) << 32) | u64::from(pixel.y);
    self.current_pixel.store(packed, Ordering::Relaxed);
  }

  #[must_use]
  #[expect(clippy::cast_possible_truncation, reason = "low 32 bits store packed y coordinate")]
  pub fn current_pixel(&self) -> Option<Point<u32>> {
    let packed = self.current_pixel.load(Ordering::Relaxed);
    if packed == NO_PIXEL { None } else { Some(Point::new((packed >> 32) as u32, packed as u32)) }
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<Interrupt>();
  assert_send_sync::<SplitEligibility>();
  assert_send_sync::<TaskControl>();
};

#[cfg(test)]
#[path = "task_control_test.rs"]
mod tests;
