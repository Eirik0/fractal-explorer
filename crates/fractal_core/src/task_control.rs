use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use crate::geometry::Point;

const NO_PIXEL: u64 = u64::MAX;
const INTERRUPT_NONE: u8 = 0;
const INTERRUPT_SPLIT: u8 = 1;
const INTERRUPT_CANCEL: u8 = 2;
const INTERRUPT_YIELD: u8 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interrupt {
  Cancel,
  Split,
  Yield,
}

#[derive(Debug)]
pub struct TaskControl {
  can_split: AtomicBool,
  interrupt_flag: AtomicU8,
  current_pass: AtomicU8,
  samples_remaining: AtomicU64,
  current_pixel: AtomicU64,
}

impl TaskControl {
  #[must_use]
  pub const fn new(samples_remaining: u64, initial_pass: u8, can_split: bool) -> Self {
    Self {
      can_split: AtomicBool::new(can_split),
      interrupt_flag: AtomicU8::new(INTERRUPT_NONE),
      current_pass: AtomicU8::new(initial_pass),
      samples_remaining: AtomicU64::new(samples_remaining),
      current_pixel: AtomicU64::new(NO_PIXEL),
    }
  }

  #[must_use]
  #[inline]
  pub fn is_interrupted(&self) -> bool {
    self.interrupt_flag.load(Ordering::Relaxed) != INTERRUPT_NONE
  }

  /// Checks whether this task has been interrupted.
  ///
  /// # Errors
  ///
  /// Returns the active [`Interrupt`] reason when split, cancel, or yield has been requested.
  #[inline]
  pub fn check_interrupt(&self) -> Result<(), Interrupt> {
    match self.interrupt_flag.load(Ordering::Relaxed) {
      INTERRUPT_NONE => Ok(()),
      INTERRUPT_CANCEL => Err(Interrupt::Cancel),
      INTERRUPT_SPLIT => Err(Interrupt::Split),
      INTERRUPT_YIELD => Err(Interrupt::Yield),
      _ => unreachable!("interrupt flag only stores known variants"),
    }
  }

  #[must_use]
  pub fn can_split_above(&self, min_samples: u64) -> bool {
    self.can_split.load(Ordering::Relaxed)
      && self.interrupt_flag.load(Ordering::Relaxed) == INTERRUPT_NONE
      && self.samples_remaining() > min_samples
  }

  /// Marks a previously indivisible coarse sub-view eligible to split once it advances to a
  /// `step == 1` pass with more than one pixel.
  #[inline]
  pub fn enable_split(&self) {
    self.can_split.store(true, Ordering::Relaxed);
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

  #[must_use]
  pub fn is_splitting(&self) -> bool {
    self.interrupt_flag.load(Ordering::Relaxed) == INTERRUPT_SPLIT
  }

  pub fn request_split(&self) {
    self.interrupt_flag.store(INTERRUPT_SPLIT, Ordering::Relaxed);
  }

  pub fn request_cancel(&self) {
    self.interrupt_flag.store(INTERRUPT_CANCEL, Ordering::Relaxed);
  }

  /// Requests a cooperative time-slice yield without overriding a pending split or cancel.
  ///
  /// `proof-ref: concurrency_01#cooperative-time-slice-monotonic-progress`
  #[inline]
  pub fn request_yield(&self) {
    let _previous = self.interrupt_flag.compare_exchange(
      INTERRUPT_NONE,
      INTERRUPT_YIELD,
      Ordering::Relaxed,
      Ordering::Relaxed,
    );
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
  assert_send_sync::<TaskControl>();
};

#[cfg(test)]
#[path = "task_control_test.rs"]
mod tests;
