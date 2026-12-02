use super::cycle_detector::CycleDetector;
use crate::cartesian_space::Point;

#[expect(clippy::suboptimal_flops, reason = "avoid software libm::fma calls in per-pixel cardioid and bulb checks")]
pub fn escape_time(c: Point<f64>, max_iterations: u32) -> u32 {
  let y_sq_init = c.y * c.y;
  let x_shifted = c.x - 0.25;
  let q = x_shifted * x_shifted + y_sq_init;
  let bulb_x = c.x + 1.0;
  if q * (q + x_shifted) < 0.25 * y_sq_init || bulb_x * bulb_x + y_sq_init < 0.0625 {
    return max_iterations;
  }
  if max_iterations == 0 {
    return 0;
  }

  let mut cycle_detector = CycleDetector::new(c.x, c.y);
  let (mut x, mut y) = (c.x, c.y);
  let (mut x_sq, mut y_sq) = (x * x, y_sq_init);
  let mut iterations = 1;

  while x_sq + y_sq < 4.0 && iterations < max_iterations {
    let xy = x * y;
    (x, y) = (x_sq - y_sq + c.x, xy + xy + c.y);
    if cycle_detector.check(x, y) {
      return max_iterations;
    }
    (x_sq, y_sq) = (x * x, y * y);
    iterations += 1;
  }

  iterations
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_mandelbrot_bulb_and_exterior_points() {
    assert_eq!(escape_time(Point::new(0.0, 0.0), 500_000), 500_000);
    assert_eq!(escape_time(Point::new(-1.0, 0.0), 500_000), 500_000);

    // Period-3 island center.
    assert_eq!(escape_time(Point::new(-1.754_877_666_246_692_7, 0.0), 5_000), 5_000);

    assert_eq!(escape_time(Point::new(2.5, 0.0), 0), 0);
    assert_eq!(escape_time(Point::new(2.5, 0.0), 1_000), 1);
    assert_eq!(escape_time(Point::new(0.5, 0.5), 1_000), 5);
  }
}
