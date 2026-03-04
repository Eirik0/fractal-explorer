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
  limit: u32,
  counter: u32,
  tortoise_x: f64,
  tortoise_y: f64,
}

impl CycleDetector {
  const fn new(start_x: f64, start_y: f64) -> Self {
    Self { limit: 1, counter: 1, tortoise_x: start_x, tortoise_y: start_y }
  }

  #[allow(clippy::float_cmp)]
  fn check(&mut self, hare_x: f64, hare_y: f64) -> bool {
    // bitwise comparisons have false negatives whereas epsilon-based comparisons have false positives
    if hare_x == self.tortoise_x && hare_y == self.tortoise_y {
      return true;
    }
    self.counter -= 1;
    if self.counter == 0 {
      self.limit = self.limit.saturating_mul(2);
      self.counter = self.limit;
      (self.tortoise_x, self.tortoise_y) = (hare_x, hare_y);
    }
    false
  }
}
