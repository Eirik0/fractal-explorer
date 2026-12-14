#![forbid(unsafe_code)]

use fractal_core::Point;

use super::cycle_detector::CycleDetector;
use super::model::{INTERRUPT_POLL_INTERVAL, Julia};

macro_rules! plain_mul_add {
  ($a:expr, $b:expr, $c:expr) => {
    ($a) * ($b) + ($c)
  };
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
macro_rules! fma_mul_add {
  ($a:expr, $b:expr, $c:expr) => {{
    #[expect(
      clippy::disallowed_methods,
      reason = "fma_mul_add is invoked solely inside #[target_feature] hardware-FMA kernels"
    )]
    let out = ($a).mul_add($b, $c);
    out
  }};
}

// NaN-safe `< 4.0` escape-time bailout with cardioid/period-2 bulb shortcuts and Brent cycle checks
// (doc-ref: math_01_ieee754_and_kernels.md#nan-safe-bailout-polarities-and-cycle-detection).
macro_rules! define_scalar_kernels {
  ($(#[$attr:meta])* $iterate_fn:ident, $mandelbrot_fn:ident, $julia_fn:ident, $mul_add:ident) => {
    $(#[$attr])*
    pub(super) fn $mandelbrot_fn(
      c: Point<f64>,
      max_iterations: u32,
      should_interrupt: impl FnMut() -> bool,
    ) -> Option<u32> {
      let y_sq_init = c.y * c.y;
      let x_shifted = c.x - 0.25;
      let q = $mul_add!(x_shifted, x_shifted, y_sq_init);
      let bulb_x = c.x + 1.0;
      if q * (q + x_shifted) < 0.25 * y_sq_init || $mul_add!(bulb_x, bulb_x, y_sq_init) < 0.0625 {
        return Some(max_iterations);
      }
      if max_iterations == 0 {
        return Some(0);
      }
      $iterate_fn(c, c, 1, max_iterations, should_interrupt)
    }

    $(#[$attr])*
    pub(super) fn $julia_fn(
      julia: Julia,
      z: Point<f64>,
      max_iterations: u32,
      should_interrupt: impl FnMut() -> bool,
    ) -> Option<u32> {
      $iterate_fn(julia.c, z, 0, max_iterations, should_interrupt)
    }

    $(#[$attr])*
    #[inline]
    fn $iterate_fn(
      c: Point<f64>,
      z: Point<f64>,
      start_iter: u32,
      max_iterations: u32,
      mut should_interrupt: impl FnMut() -> bool,
    ) -> Option<u32> {
      let (mut x, mut y) = (z.x, z.y);
      let (mut x_sq, mut y_sq) = (x * x, y * y);
      let mut iterations = start_iter;
      let mut cycle_detector = CycleDetector::new(x, y);

      while x_sq + y_sq < 4.0 && iterations < max_iterations {
        let chunk_end = iterations.saturating_add(INTERRUPT_POLL_INTERVAL).min(max_iterations);
        while x_sq + y_sq < 4.0 && iterations < chunk_end {
          let next_x = (x_sq - y_sq) + c.x;
          let next_y = $mul_add!(x + x, y, c.y);
          (x, y) = (next_x, next_y);
          if cycle_detector.check(x, y) {
            return Some(max_iterations);
          }
          (x_sq, y_sq) = (x * x, y * y);
          iterations += 1;
        }
        if x_sq + y_sq < 4.0 && iterations < max_iterations && should_interrupt() {
          return None;
        }
      }

      Some(iterations)
    }
  };
}

define_scalar_kernels!(iterate_plain, mandelbrot_plain, julia_plain, plain_mul_add);

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
define_scalar_kernels!(
  #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
  #[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
  iterate_fma,
  mandelbrot_fma,
  julia_fma,
  fma_mul_add
);

#[cfg(test)]
mod tests {
  use super::*;

  fn mandelbrot_uninterrupted(c: Point<f64>, max_iterations: u32) -> u32 {
    mandelbrot_plain(c, max_iterations, || false).expect("uninterrupted escape_time must complete")
  }

  fn julia_uninterrupted(julia: Julia, z: Point<f64>, max_iterations: u32) -> u32 {
    julia_plain(julia, z, max_iterations, || false)
      .expect("uninterrupted escape_time must complete")
  }

  #[test]
  fn test_mandelbrot_bulb_and_exterior_points() {
    assert_eq!(mandelbrot_uninterrupted(Point::new(0.0, 0.0), 500_000), 500_000);
    assert_eq!(mandelbrot_uninterrupted(Point::new(-1.0, 0.0), 500_000), 500_000);

    // Period-3 island center.
    assert_eq!(mandelbrot_uninterrupted(Point::new(-1.754_877_666_246_692_7, 0.0), 5_000), 5_000);

    assert_eq!(mandelbrot_uninterrupted(Point::new(2.5, 0.0), 0), 0);
    assert_eq!(mandelbrot_uninterrupted(Point::new(2.5, 0.0), 1_000), 1);
    assert_eq!(mandelbrot_uninterrupted(Point::new(0.5, 0.5), 1_000), 5);
  }

  #[test]
  fn test_julia_interior_cycles_and_exterior_escape() {
    let origin_julia = Julia { c: Point::new(0.0, 0.0) };
    assert_eq!(julia_uninterrupted(origin_julia, Point::new(0.0, 0.0), 10_000), 10_000);
    assert_eq!(julia_uninterrupted(origin_julia, Point::new(0.5, 0.0), 1_000), 1_000);
    assert_eq!(julia_uninterrupted(origin_julia, Point::new(2.0, 0.0), 1_000), 0);
    assert_eq!(julia_uninterrupted(origin_julia, Point::new(1.5, 0.0), 1_000), 1);
    assert_eq!(julia_uninterrupted(origin_julia, Point::new(1.2, 0.0), 1_000), 2);

    let period_two_julia = Julia { c: Point::new(-1.0, 0.0) };
    assert_eq!(julia_uninterrupted(period_two_julia, Point::new(0.0, 0.0), 50_000), 50_000);
  }
}
