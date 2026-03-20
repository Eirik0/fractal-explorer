use super::cycle_detector::CycleDetector;
use crate::cartesian_space::Point;

/// Calculates the escape time for a point in the Mandelbrot set.
pub fn escape_time(c: Point<f64>, max_iterations: u32) -> u32 {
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
