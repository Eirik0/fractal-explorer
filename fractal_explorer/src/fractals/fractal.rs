use super::{julia, mandelbrot};
use crate::cartesian_space::Point;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fractal {
  Julia { julia: julia::Julia },
  Mandelbrot,
}

impl Fractal {
  pub fn escape_time(&self, p: Point<f64>, max_iterations: u32) -> u32 {
    match self {
      Self::Julia { julia } => julia.escape_time(p, max_iterations),
      Self::Mandelbrot => mandelbrot::escape_time(p, max_iterations),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::fractals::Julia;

  #[test]
  fn test_fractal_dispatch_matches_underlying_implementations() {
    let mandelbrot = Fractal::Mandelbrot;
    assert_eq!(mandelbrot.escape_time(Point::new(0.0, 0.0), 1_000), 1_000);
    assert_eq!(mandelbrot.escape_time(Point::new(0.5, 0.5), 1_000), mandelbrot::escape_time(Point::new(0.5, 0.5), 1_000));

    let julia = Julia { c: Point::new(-0.8, 0.156) };
    let julia_fractal = Fractal::Julia { julia };
    assert_eq!(julia_fractal.escape_time(Point::new(0.1, 0.2), 1_000), julia.escape_time(Point::new(0.1, 0.2), 1_000));
    assert_eq!(julia_fractal.escape_time(Point::new(3.0, 0.0), 1_000), 0);
  }
}
