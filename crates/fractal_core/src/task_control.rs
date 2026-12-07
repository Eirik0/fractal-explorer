use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use crate::cartesian_space::Point;

const NO_PIXEL: u64 = u64::MAX;
const INTERRUPT_NONE: u8 = 0;
const INTERRUPT_SPLIT: u8 = 1;
const INTERRUPT_CANCEL: u8 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interrupt {
  Cancel,
  Split,
}

#[derive(Debug)]
pub struct TaskControl {
  interrupt_flag: AtomicU8,
  samples_remaining: AtomicU64,
  can_split: bool,
  current_pixel: AtomicU64,
}

impl TaskControl {
  #[must_use]
  pub const fn new(samples_remaining: u64, can_split: bool) -> Self {
    Self {
      interrupt_flag: AtomicU8::new(INTERRUPT_NONE),
      samples_remaining: AtomicU64::new(samples_remaining),
      can_split,
      current_pixel: AtomicU64::new(NO_PIXEL),
    }
  }

  #[inline]
  #[must_use]
  pub fn is_interrupted(&self) -> bool {
    self.interrupt_flag.load(Ordering::Relaxed) != INTERRUPT_NONE
  }

  /// Checks whether this task has been interrupted.
  ///
  /// # Errors
  ///
  /// Returns the active [`Interrupt`] reason when split or cancel has been requested.
  #[inline]
  pub fn check_interrupt(&self) -> Result<(), Interrupt> {
    let flag = self.interrupt_flag.load(Ordering::Relaxed);
    if flag == INTERRUPT_NONE {
      return Ok(());
    }
    Err(if flag == INTERRUPT_CANCEL { Interrupt::Cancel } else { Interrupt::Split })
  }

  #[inline]
  #[must_use]
  pub fn samples_remaining(&self) -> u64 {
    self.samples_remaining.load(Ordering::Relaxed)
  }

  #[inline]
  pub fn set_samples_remaining(&self, remaining: u64) {
    self.samples_remaining.store(remaining, Ordering::Relaxed);
  }

  #[inline]
  #[must_use]
  pub fn is_splitting(&self) -> bool {
    self.interrupt_flag.load(Ordering::Relaxed) == INTERRUPT_SPLIT
  }

  #[inline]
  #[must_use]
  pub fn can_split_above(&self, min_samples: u64) -> bool {
    self.can_split && self.interrupt_flag.load(Ordering::Relaxed) == INTERRUPT_NONE && self.samples_remaining() > min_samples
  }

  #[inline]
  pub fn request_split(&self) {
    self.interrupt_flag.store(INTERRUPT_SPLIT, Ordering::Relaxed);
  }

  #[inline]
  pub fn request_cancel(&self) {
    self.interrupt_flag.store(INTERRUPT_CANCEL, Ordering::Relaxed);
  }

  #[inline]
  pub fn set_current_pixel(&self, pixel: Point<u32>) {
    let packed = (u64::from(pixel.x) << 32) | u64::from(pixel.y);
    self.current_pixel.store(packed, Ordering::Relaxed);
  }

  #[inline]
  #[must_use]
  #[expect(clippy::cast_possible_truncation, reason = "low 32 bits store packed y coordinate")]
  pub fn current_pixel(&self) -> Option<Point<u32>> {
    let packed = self.current_pixel.load(Ordering::Relaxed);
    if packed == NO_PIXEL { None } else { Some(Point::new((packed >> 32) as u32, packed as u32)) }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_task_control_current_pixel_and_interrupt_transitions() {
    let control = TaskControl::new(100, true);
    assert_eq!(control.current_pixel(), None);
    assert!(!control.is_interrupted());
    assert_eq!(control.check_interrupt(), Ok(()));
    assert!(control.can_split_above(50));

    control.set_current_pixel(Point::new(0, 0));
    assert_eq!(control.current_pixel(), Some(Point::new(0, 0)));

    control.set_current_pixel(Point::new(3_840, 2_160));
    assert_eq!(control.current_pixel(), Some(Point::new(3_840, 2_160)));

    control.request_split();
    assert!(control.is_interrupted());
    assert!(control.is_splitting());
    assert!(!control.can_split_above(50));
    assert_eq!(control.check_interrupt(), Err(Interrupt::Split));

    control.request_cancel();
    assert!(control.is_interrupted());
    assert_eq!(control.check_interrupt(), Err(Interrupt::Cancel));
  }
}
