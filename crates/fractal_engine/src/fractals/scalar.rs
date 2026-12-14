#![forbid(unsafe_code)]

use fractal_core::Point;

use super::cycle_detector::CycleDetector;
use super::model::{INTERRUPT_POLL_INTERVAL, Julia};

macro_rules! plain_mul_add {
  ($a:expr, $b:expr, $c:expr) => {
    ($a) * ($b) + ($c)
  };
}

#[cfg(any(target_arch = "x86_64", all(target_arch = "aarch64", not(miri))))]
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
macro_rules! iterate_loop_body {
  (
    $c:expr,
    $z:expr,
    $start_iter:expr,
    $max_iterations:expr,
    $should_interrupt:ident,
    $mul_add:ident
  ) => {{
    let (mut x, mut y) = ($z.x, $z.y);
    let (mut x_sq, mut y_sq) = (x * x, y * y);
    let mut iterations = $start_iter;
    let mut cycle_detector = CycleDetector::new(x, y);

    while x_sq + y_sq < 4.0 && iterations < $max_iterations {
      let chunk_end = iterations.saturating_add(INTERRUPT_POLL_INTERVAL).min($max_iterations);
      while x_sq + y_sq < 4.0 && iterations < chunk_end {
        let next_x = (x_sq - y_sq) + $c.x;
        let next_y = $mul_add!(x + x, y, $c.y);
        (x, y) = (next_x, next_y);
        if cycle_detector.check(x, y) {
          return Some($max_iterations);
        }
        (x_sq, y_sq) = (x * x, y * y);
        iterations += 1;
      }
      if x_sq + y_sq < 4.0 && iterations < $max_iterations && $should_interrupt() {
        return None;
      }
    }

    Some(iterations)
  }};
}

pub(super) fn mandelbrot_plain(
  c: Point<f64>,
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<u32> {
  let y_sq_init = c.y * c.y;
  let x_shifted = c.x - 0.25;
  let q = plain_mul_add!(x_shifted, x_shifted, y_sq_init);
  let bulb_x = c.x + 1.0;
  if q * (q + x_shifted) < 0.25 * y_sq_init || plain_mul_add!(bulb_x, bulb_x, y_sq_init) < 0.0625 {
    return Some(max_iterations);
  }
  if max_iterations == 0 {
    return Some(0);
  }
  iterate_plain(c, c, 1, max_iterations, should_interrupt)
}

pub(super) fn julia_plain(
  julia: Julia,
  z: Point<f64>,
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<u32> {
  iterate_plain(julia.c, z, 0, max_iterations, should_interrupt)
}

#[cfg(any(target_arch = "x86_64", all(target_arch = "aarch64", not(miri))))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
#[cfg_attr(all(target_arch = "aarch64", not(miri)), target_feature(enable = "neon"))]
pub(super) fn mandelbrot_fma(
  c: Point<f64>,
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<u32> {
  let y_sq_init = c.y * c.y;
  let x_shifted = c.x - 0.25;
  let q = fma_mul_add!(x_shifted, x_shifted, y_sq_init);
  let bulb_x = c.x + 1.0;
  if q * (q + x_shifted) < 0.25 * y_sq_init || fma_mul_add!(bulb_x, bulb_x, y_sq_init) < 0.0625 {
    return Some(max_iterations);
  }
  if max_iterations == 0 {
    return Some(0);
  }
  iterate_fma(c, c, 1, max_iterations, should_interrupt)
}

#[cfg(any(target_arch = "x86_64", all(target_arch = "aarch64", not(miri))))]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
#[cfg_attr(all(target_arch = "aarch64", not(miri)), target_feature(enable = "neon"))]
pub(super) fn julia_fma(
  julia: Julia,
  z: Point<f64>,
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<u32> {
  iterate_fma(julia.c, z, 0, max_iterations, should_interrupt)
}

#[inline]
fn iterate_plain(
  c: Point<f64>,
  z: Point<f64>,
  start_iter: u32,
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<u32> {
  iterate_loop_body!(c, z, start_iter, max_iterations, should_interrupt, plain_mul_add)
}

#[cfg(any(target_arch = "x86_64", all(target_arch = "aarch64", not(miri))))]
#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,fma"))]
#[cfg_attr(all(target_arch = "aarch64", not(miri)), target_feature(enable = "neon"))]
fn iterate_fma(
  c: Point<f64>,
  z: Point<f64>,
  start_iter: u32,
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<u32> {
  iterate_loop_body!(c, z, start_iter, max_iterations, should_interrupt, fma_mul_add)
}

#[cfg(test)]
#[path = "scalar_test.rs"]
mod tests;
