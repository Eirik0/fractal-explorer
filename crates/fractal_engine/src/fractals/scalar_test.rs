use proptest::prelude::*;

use super::*;

fn mandelbrot_uninterrupted(c: Point<f64>, max_iterations: u32) -> u32 {
  mandelbrot_plain(c, max_iterations, || false).expect("uninterrupted escape_time must complete")
}

fn julia_uninterrupted(julia: Julia, z: Point<f64>, max_iterations: u32) -> u32 {
  julia_plain(julia, z, max_iterations, || false).expect("uninterrupted escape_time must complete")
}

#[test]
fn mandelbrot_bulb_and_exterior_points() {
  assert_eq!(mandelbrot_uninterrupted(Point::new(0.0, 0.0), 500_000), 500_000);
  assert_eq!(mandelbrot_uninterrupted(Point::new(-1.0, 0.0), 500_000), 500_000);

  // Period-3 island center.
  assert_eq!(mandelbrot_uninterrupted(Point::new(-1.754_877_666_246_692_7, 0.0), 5_000), 5_000);

  assert_eq!(mandelbrot_uninterrupted(Point::new(2.5, 0.0), 0), 0);
  assert_eq!(mandelbrot_uninterrupted(Point::new(2.5, 0.0), 1_000), 1);
  assert_eq!(mandelbrot_uninterrupted(Point::new(0.5, 0.5), 1_000), 5);
}

#[test]
fn julia_interior_cycles_and_exterior_escape() {
  let origin_julia = Julia { c: Point::new(0.0, 0.0) };
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(0.0, 0.0), 10_000), 10_000);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(0.5, 0.0), 1_000), 1_000);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(2.0, 0.0), 1_000), 0);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(1.5, 0.0), 1_000), 1);
  assert_eq!(julia_uninterrupted(origin_julia, Point::new(1.2, 0.0), 1_000), 2);

  let period_two_julia = Julia { c: Point::new(-1.0, 0.0) };
  assert_eq!(julia_uninterrupted(period_two_julia, Point::new(0.0, 0.0), 50_000), 50_000);
}

#[test]
fn cardioid_and_period_two_bulb_shortcuts_bypass_iteration_without_polling_interrupts() {
  // Strictly inside the main cardioid (`mu = 0.9999 * e^{i}`, > 300k steps to converge without
  // the shortcut) and strictly inside the period-2 bulb (`radius = 0.2499 < 0.25`, > 90k steps to
  // converge without the shortcut). Both must short-circuit before the first 4,096-step poll.
  let cardioid_near_boundary = Point::new(0.374_07, 0.193_55);
  let period_two_near_boundary = Point::new(-0.865_0, 0.210_3);
  let dispatch = crate::fractals::simd::KernelDispatch::detect();

  for point in [cardioid_near_boundary, period_two_near_boundary] {
    let mut plain_polls = 0_u32;
    assert_eq!(
      mandelbrot_plain(point, 10_000, || {
        plain_polls += 1;
        true
      }),
      Some(10_000),
      "mandelbrot_plain must short-circuit interior shortcut for {point:?}"
    );
    assert_eq!(plain_polls, 0);

    let mut dispatch_polls = 0_u32;
    assert_eq!(
      dispatch.eval_1(crate::fractals::model::Fractal::Mandelbrot, point, 10_000, || {
        dispatch_polls += 1;
        true
      }),
      Some(10_000),
      "active dispatch must short-circuit interior shortcut for {point:?}"
    );
    assert_eq!(dispatch_polls, 0);
  }
}

fn any_weird_f64() -> impl Strategy<Value = f64> {
  prop_oneof![
    -3.0_f64..=3.0,
    any::<f64>(),
    Just(f64::NAN),
    Just(f64::INFINITY),
    Just(f64::NEG_INFINITY),
    Just(f64::MIN_POSITIVE),
    Just(0.0),
    Just(-0.0),
  ]
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_escape_time_terminates_cleanly_on_nan_infinity_and_extreme_floats(
    cx in any_weird_f64(),
    cy in any_weird_f64(),
    zx in any_weird_f64(),
    zy in any_weird_f64(),
    max_iter in 0_u32..=64,
  ) {
    let m = mandelbrot_uninterrupted(Point::new(cx, cy), max_iter);
    let j = julia_uninterrupted(Julia { c: Point::new(cx, cy) }, Point::new(zx, zy), max_iter);
    prop_assert!(m <= max_iter);
    prop_assert!(j <= max_iter);
  }

  #[test]
  fn prop_mandelbrot_matches_julia_at_origin_is_conjugate_symmetric_and_monotone(
    cx in -3.0_f64..=3.0,
    cy in -3.0_f64..=3.0,
    max_iter in 0_u32..=128,
    extra_iter in 0_u32..=128,
  ) {
    let c = Point::new(cx, cy);
    let m = mandelbrot_uninterrupted(c, max_iter);
    let j = julia_uninterrupted(Julia { c }, Point::new(0.0, 0.0), max_iter);
    prop_assert_eq!(m, j);

    let conj = mandelbrot_uninterrupted(Point::new(cx, -cy), max_iter);
    prop_assert_eq!(m, conj);

    let deeper = mandelbrot_uninterrupted(c, max_iter + extra_iter);
    if m < max_iter {
      prop_assert_eq!(deeper, m);
    } else {
      prop_assert!(deeper >= max_iter);
    }
  }
}
