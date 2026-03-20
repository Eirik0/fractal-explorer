mod cycle_detector;
mod mandelbrot;

use crate::cartesian_space::Point;

#[derive(Clone, Copy, Debug)]
pub enum Fractal {
  Mandelbrot,
}

impl Fractal {
  pub fn escape_time(&self, p: Point<f64>, max_iterations: u32) -> u32 {
    match self {
      Self::Mandelbrot => mandelbrot::escape_time(p, max_iterations),
    }
  }
}
