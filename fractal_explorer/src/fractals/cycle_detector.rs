/// Checks for cycles using a variation of Brent's cycle finding algorithm.
pub struct CycleDetector {
  interval: u32,
  countdown: u32,
  tortoise_x: f64,
  tortoise_y: f64,
}

impl CycleDetector {
  pub(crate) const fn new(tortoise_x: f64, tortoise_y: f64) -> Self {
    Self { interval: 1, countdown: 1, tortoise_x, tortoise_y }
  }

  #[allow(clippy::float_cmp)]
  pub(crate) fn check(&mut self, hare_x: f64, hare_y: f64) -> bool {
    // bitwise comparisons have false negatives whereas epsilon-based comparisons have false positives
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
