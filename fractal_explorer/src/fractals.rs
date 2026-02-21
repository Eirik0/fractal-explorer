use crate::cartesian_space::Point;

pub const fn mandelbrot_escape_time(c: Point<f64>, max_iterations: u32) -> u32 {
  // TODO implement period 2 checking

  let mut iterations = 0;

  let mut x = 0.0;
  let mut y = 0.0;

  let mut x_sq = 0.0;
  let mut y_sq = 0.0;

  while x_sq + y_sq < 4.0 && iterations < max_iterations {
    let xy = x * y;

    x = x_sq - y_sq + c.x;
    y = xy + xy + c.y;

    x_sq = x * x;
    y_sq = y * y;

    iterations += 1;
  }

  iterations
}
