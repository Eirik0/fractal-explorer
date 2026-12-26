#![forbid(unsafe_code)]

use fractal_core::ViewportView;

use super::model::INTERRUPT_POLL_INTERVAL;
use super::*;

#[test]
fn per_fractal_default_views_match_canonical_framing() {
  let mandelbrot = Fractal::Mandelbrot.default_view();
  assert_eq!(mandelbrot, ViewportView::new(Point::new(-0.6, 0.0), 3.1, 0.0));

  let julia = Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } }.default_view();
  assert_eq!(julia, ViewportView::new(Point::new(0.0, 0.0), 3.2, 0.0));
}

#[test]
fn mandelbrot_matches_julia_at_origin() {
  for p in
    [Point::new(0.0, 0.0), Point::new(2.5, 0.0), Point::new(0.5, 0.5), Point::new(-0.75, 0.1)]
  {
    for max_iterations in [0, 1, 2, 10, 256] {
      assert_eq!(
        escape_time_uninterrupted(Fractal::Mandelbrot, p, max_iterations),
        escape_time_uninterrupted(
          Fractal::Julia { julia: Julia { c: p } },
          Point::new(0.0, 0.0),
          max_iterations,
        ),
      );
    }
  }
}

#[test]
fn escape_time_polls_interrupt_in_chunks_and_aborts_cleanly() {
  // Just outside the main cardioid cusp so the cardioid shortcut does not skip iteration, while
  // requiring > 100,000 iterations to escape.
  let cusp = Point::new(0.25 + 1.0e-10, 0.0);

  // 20,000 iterations spans 4 full 4,096-step chunks (16,384) plus a 3,616-step final chunk that
  // reaches max_iterations without firing a trailing interrupt poll.
  let mut full_mandelbrot_polls = 0_u32;
  assert_eq!(
    Fractal::Mandelbrot.escape_time(cusp, 20_000, || {
      full_mandelbrot_polls += 1;
      false
    }),
    Some(20_000)
  );
  assert_eq!(full_mandelbrot_polls, 4);

  let mut full_julia_polls = 0_u32;
  assert_eq!(
    Fractal::Julia { julia: Julia { c: cusp } }.escape_time(Point::new(0.0, 0.0), 20_000, || {
      full_julia_polls += 1;
      false
    }),
    Some(20_000)
  );
  assert_eq!(full_julia_polls, 4);

  let mut mandelbrot_polls = 0_u32;
  let mandelbrot_result = Fractal::Mandelbrot.escape_time(cusp, 100_000, || {
    mandelbrot_polls += 1;
    mandelbrot_polls == 2
  });
  assert_eq!(mandelbrot_result, None);
  assert_eq!(mandelbrot_polls, 2);

  let mut julia_polls = 0_u32;
  let julia_result =
    Fractal::Julia { julia: Julia { c: cusp } }.escape_time(Point::new(0.0, 0.0), 100_000, || {
      julia_polls += 1;
      julia_polls == 3
    });
  assert_eq!(julia_result, None);
  assert_eq!(julia_polls, 3);
}

#[test]
fn escape_time_skips_interrupt_poll_when_finishing_within_first_chunk() {
  let cusp = Point::new(0.25 + 1.0e-10, 0.0);
  let mut mandelbrot_polls = 0_u32;
  assert_eq!(
    Fractal::Mandelbrot.escape_time(cusp, INTERRUPT_POLL_INTERVAL, || {
      mandelbrot_polls += 1;
      true
    }),
    Some(INTERRUPT_POLL_INTERVAL)
  );
  assert_eq!(mandelbrot_polls, 0);

  let mut julia_polls = 0_u32;
  assert_eq!(
    Fractal::Julia { julia: Julia { c: cusp } }.escape_time(
      Point::new(0.0, 0.0),
      INTERRUPT_POLL_INTERVAL,
      || {
        julia_polls += 1;
        true
      },
    ),
    Some(INTERRUPT_POLL_INTERVAL)
  );
  assert_eq!(julia_polls, 0);
}

fn escape_time_uninterrupted(fractal: Fractal, p: Point<f64>, max_iterations: u32) -> u32 {
  fractal.escape_time(p, max_iterations, || false).expect("uninterrupted escape_time must complete")
}
