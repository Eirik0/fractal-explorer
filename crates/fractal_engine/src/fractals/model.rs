#![forbid(unsafe_code)]

use fractal_core::Point;

pub(super) const INTERRUPT_POLL_INTERVAL: u32 = 4_096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Julia {
  pub c: Point<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fractal {
  Julia { julia: Julia },
  Mandelbrot,
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<Julia>();
  assert_send_sync::<Fractal>();
};
