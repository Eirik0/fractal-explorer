#![forbid(unsafe_code)]

use fractal_core::{Point, ViewportView};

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

impl Fractal {
  /// Returns the canonical resolution-invariant default camera framing for this fractal family.
  #[must_use]
  pub const fn default_view(self) -> ViewportView {
    match self {
      Self::Mandelbrot => ViewportView::new(Point::new(-0.6, 0.0), 3.1, 0.0),
      Self::Julia { .. } => ViewportView::new(Point::new(0.0, 0.0), 3.2, 0.0),
    }
  }
}

const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  assert_send_sync::<Julia>();
  assert_send_sync::<Fractal>();
  let mandelbrot = Fractal::Mandelbrot.default_view();
  assert!(mandelbrot.span > 0.0);
  let julia = Fractal::Julia { julia: Julia { c: Point::new(0.0, 0.0) } }.default_view();
  assert!(julia.span > 0.0);
};
