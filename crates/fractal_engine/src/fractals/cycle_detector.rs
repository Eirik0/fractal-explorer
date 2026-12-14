#![forbid(unsafe_code)]

/// Checks for periodic orbits using Brent's power-of-two cycle detection algorithm.
///
/// See `doc-ref: math_01_ieee754_and_kernels.md#nan-safe-bailout-polarities-and-cycle-detection`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CycleDetector {
  interval: u32,
  countdown: u32,
  tortoise_x: f64,
  tortoise_y: f64,
}

impl CycleDetector {
  #[must_use]
  pub(super) const fn new(tortoise_x: f64, tortoise_y: f64) -> Self {
    Self { interval: 1, countdown: 1, tortoise_x, tortoise_y }
  }

  #[expect(
    clippy::float_cmp,
    reason = "exact IEEE-754 bit equality avoids false cycle positives near attractors"
  )]
  pub(super) fn check(&mut self, hare_x: f64, hare_y: f64) -> bool {
    if hare_x == self.tortoise_x && hare_y == self.tortoise_y {
      return true;
    }
    self.countdown -= 1;
    if self.countdown == 0 {
      self.interval = self.interval.saturating_mul(2);
      self.countdown = self.interval;
      (self.tortoise_x, self.tortoise_y) = (hare_x, hare_y);
    }
    false
  }
}

#[cfg(test)]
#[path = "cycle_detector_test.rs"]
mod tests;
