use crate::cartesian_space::Point;

/// Calculates the escape time for a point in the Mandelbrot set.
pub fn mandelbrot_escape_time(c: Point<f64>, max_iterations: u32) -> u32 {
  let mut cycle_detector = CycleDetector::new(c.x, c.y);
  let (mut x, mut y) = (c.x, c.y);
  let (mut x_sq, mut y_sq) = (x * x, y * y);
  let mut iterations = 0;

  while x_sq + y_sq < 4.0 && iterations < max_iterations {
    let xy = x * y;
    (x, y) = (x_sq - y_sq + c.x, xy + xy + c.y);
    if cycle_detector.check(x, y) {
      return max_iterations;
    }
    (x_sq, y_sq) = (x * x, y * y);
    iterations += 1;
  }
  // TODO: consider smooth coloring

  iterations
}

/// Checks for cycles using a variation of Brent's cycle finding algorithm.
struct CycleDetector {
  interval: u32,
  countdown: u32,
  tortoise_x: f64,
  tortoise_y: f64,
}

impl CycleDetector {
  const fn new(tortoise_x: f64, tortoise_y: f64) -> Self {
    Self { interval: 1, countdown: 1, tortoise_x, tortoise_y }
  }

  #[allow(clippy::float_cmp)]
  fn check(&mut self, hare_x: f64, hare_y: f64) -> bool {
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
