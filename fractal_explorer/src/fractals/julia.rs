use super::cycle_detector::CycleDetector;
use crate::cartesian_space::Point;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Julia {
  pub c: Point<f64>,
}

impl Julia {
  /// Calculates the escape time for a point in the Julia set.
  pub fn escape_time(&self, z: Point<f64>, max_iterations: u32) -> u32 {
    let mut cycle_detector = CycleDetector::new(z.x, z.y);
    let (mut x, mut y) = (z.x, z.y);
    let (mut x_sq, mut y_sq) = (x * x, y * y);
    let mut iterations = 0;

    while x_sq + y_sq < 4.0 && iterations < max_iterations {
      let xy = x * y;
      (x, y) = (x_sq - y_sq + self.c.x, xy + xy + self.c.y);
      if cycle_detector.check(x, y) {
        return max_iterations;
      }
      (x_sq, y_sq) = (x * x, y * y);
      iterations += 1;
    }

    iterations
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_julia_interior_cycles_and_exterior_escape() {
    let origin_julia = Julia { c: Point::new(0.0, 0.0) };
    assert_eq!(origin_julia.escape_time(Point::new(0.0, 0.0), 10_000), 10_000);
    assert_eq!(origin_julia.escape_time(Point::new(0.5, 0.0), 1_000), 1_000);
    assert_eq!(origin_julia.escape_time(Point::new(2.0, 0.0), 1_000), 0);
    assert_eq!(origin_julia.escape_time(Point::new(1.5, 0.0), 1_000), 1);
    assert_eq!(origin_julia.escape_time(Point::new(1.2, 0.0), 1_000), 2);

    let period_two_julia = Julia { c: Point::new(-1.0, 0.0) };
    assert_eq!(period_two_julia.escape_time(Point::new(0.0, 0.0), 50_000), 50_000);
  }
}
