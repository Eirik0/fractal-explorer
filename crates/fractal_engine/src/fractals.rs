mod cycle_detector;
mod model;
mod scalar;
mod simd;

use fractal_core::Point;

pub use self::model::{Fractal, Julia};
pub(crate) use self::simd::KernelDispatch;

#[forbid(unsafe_code)]
impl Fractal {
  #[must_use]
  #[inline]
  pub fn escape_time(
    &self,
    p: Point<f64>,
    max_iterations: u32,
    should_interrupt: impl FnMut() -> bool,
  ) -> Option<u32> {
    KernelDispatch::detect().eval_1(*self, p, max_iterations, should_interrupt)
  }
}

#[cfg(test)]
#[path = "fractals_test.rs"]
mod tests;
