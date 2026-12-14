use super::*;

fn mandelbrot_uninterrupted(c: Point<f64>, max_iterations: u32) -> u32 {
  mandelbrot_plain(c, max_iterations, || false).expect("uninterrupted escape_time must complete")
}

fn julia_uninterrupted(julia: Julia, z: Point<f64>, max_iterations: u32) -> u32 {
  julia_plain(julia, z, max_iterations, || false).expect("uninterrupted escape_time must complete")
}

#[test]
fn mandelbrot_bulb_and_exterior_points() {
  assert_eq!(mandelbrot_uninterrupted(Point::new(0.0, 0.0), 500_000), 500_000);
  assert_eq!(mandelbrot_uninterrupted(Point::new(-1.0, 0.0), 500_000), 500_000);

  // Period-3 island center.
  assert_eq!(mandelbrot_uninterrupted(Point::new(-1.754_877_666_246_692_7, 0.0), 5_000), 5_000);

  assert_eq!(mandelbrot_uninterrupted(Point::new(2.5, 0.0), 0), 0);
  assert_eq!(mandelbrot_uninterrupted(Point::new(2.5, 0.0), 1_000), 1);
  assert_eq!(mandelbrot_uninterrupted(Point::new(0.5, 0.5), 1_000), 5);
}

#[test]
fn julia_interior_cycles_and_exterior_escape() {
  let origin_julia = Julia { c: Point::new(0.0, 0.0) };
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(0.0, 0.0), 10_000), 10_000);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(0.5, 0.0), 1_000), 1_000);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(2.0, 0.0), 1_000), 0);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(1.5, 0.0), 1_000), 1);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(1.2, 0.0), 1_000), 2);

  let period_two_julia = Julia { c: Point::new(-1.0, 0.0) };
  assert_eq!(julia_uninterrupted(period_two_julia, Point::new(0.0, 0.0), 50_000), 50_000);
}
