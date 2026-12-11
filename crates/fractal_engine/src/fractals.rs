mod cycle_detector;
mod scalar;
mod simd;

use fractal_core::Point;
pub(crate) use simd::KernelDispatch;

const INTERRUPT_POLL_INTERVAL: u32 = 4_096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Julia {
  pub c: Point<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fractal {
  Julia { julia: Julia },
  Mandelbrot,
}

#[forbid(unsafe_code)]
impl Fractal {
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
#[forbid(unsafe_code)]
mod tests {
  use super::*;

  fn escape_time_uninterrupted(fractal: Fractal, p: Point<f64>, max_iterations: u32) -> u32 {
    fractal
      .escape_time(p, max_iterations, || false)
      .expect("uninterrupted escape_time must complete")
  }

  #[test]
  fn test_fractal_dispatch_matches_underlying_implementations() {
    let mandelbrot = Fractal::Mandelbrot;
    assert_eq!(escape_time_uninterrupted(mandelbrot, Point::new(0.0, 0.0), 1_000), 1_000);
    assert_eq!(
      mandelbrot.escape_time(Point::new(0.5, 0.5), 1_000, || false),
      scalar::mandelbrot_plain(Point::new(0.5, 0.5), 1_000, || false)
    );

    let julia = Julia { c: Point::new(-0.8, 0.156) };
    let julia_fractal = Fractal::Julia { julia };
    assert_eq!(
      julia_fractal.escape_time(Point::new(0.1, 0.2), 1_000, || false),
      scalar::julia_plain(julia, Point::new(0.1, 0.2), 1_000, || false)
    );
    assert_eq!(escape_time_uninterrupted(julia_fractal, Point::new(3.0, 0.0), 1_000), 0);
  }

  #[test]
  fn test_mandelbrot_matches_julia_from_z0_zero() {
    let points = [
      Point::new(0.0, 0.0),
      Point::new(-1.0, 0.0),
      Point::new(-1.754_877_666_246_692_7, 0.0),
      Point::new(2.5, 0.0),
      Point::new(2.0, 0.0),
      Point::new(0.5, 0.5),
      Point::new(-0.75, 0.1),
      Point::new(0.28, 0.008),
      Point::new(-2.0, 0.0),
    ];
    for c in points {
      let julia_at_c = Fractal::Julia { julia: Julia { c } };
      for max_iterations in [0, 1, 2, 10, 256] {
        assert_eq!(
          escape_time_uninterrupted(Fractal::Mandelbrot, c, max_iterations),
          escape_time_uninterrupted(julia_at_c, Point::new(0.0, 0.0), max_iterations)
        );
      }
    }
  }

  #[test]
  fn test_escape_time_polls_interrupt_in_chunks_and_aborts_cleanly() {
    // Parabolic cusp `0.25 + 1e-10` stays inside |z| < 2 past 20,000 iterations without cycling.
    let cusp = Point::new(0.25 + 1.0e-10, 0.0);
    let max_iterations = 20_000;
    let cases = [
      (Fractal::Mandelbrot, cusp),
      (Fractal::Julia { julia: Julia { c: cusp } }, Point::new(0.0, 0.0)),
    ];

    for (fractal, point) in cases {
      let mut polls = 0_u32;
      let completed = fractal.escape_time(point, max_iterations, || {
        polls += 1;
        false
      });
      assert_eq!(completed, Some(max_iterations));
      assert_eq!(polls, 4);

      let mut abort_polls = 0_u32;
      let aborted = fractal.escape_time(point, max_iterations, || {
        abort_polls += 1;
        abort_polls == 2
      });
      assert_eq!(aborted, None);
      assert_eq!(abort_polls, 2);
    }
  }
}
