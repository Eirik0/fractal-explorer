#![forbid(unsafe_code)]

#[cfg(not(miri))]
use proptest::prelude::*;

use super::*;

fn tested_dispatches() -> Vec<KernelDispatch> {
  #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
  {
    vec![KernelDispatch::detect()]
  }
  #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
  {
    vec![KernelDispatch(KernelKind::Scalar), KernelDispatch::detect()]
  }
}

#[test]
fn simd_batch_matches_single_kernel_across_mandelbrot_and_julia() {
  #[cfg(miri)]
  const ITER_COUNTS: &[u32] = &[0, 1, 2, 16, 256];
  #[cfg(not(miri))]
  const ITER_COUNTS: &[u32] = &[0, 1, 2, 16, 256, 5_000];

  let points = [
    Point::new(0.0, 0.0),
    Point::new(-1.0, 0.0),
    Point::new(-1.754_877_666_246_692_7, 0.0),
    Point::new(0.25 + 1.0e-10, 0.0),
    Point::new(2.5, 0.0),
    Point::new(2.0, 0.0),
    Point::new(0.5, 0.5),
    Point::new(-0.75, 0.1),
    Point::new(0.28, 0.008),
    Point::new(-0.743_643_887_037_151, 0.131_825_904_205_33),
    Point::new(-2.0, 0.0),
    Point::new(0.35, -0.35),
  ];
  let julia_fractal = Fractal::Julia { julia: Julia { c: Point::new(-0.8, 0.156) } };

  for dispatch in tested_dispatches() {
    for &max_iterations in ITER_COUNTS {
      for &batch in points.as_chunks::<4>().0 {
        let expected_mandelbrot =
          batch.map(|p| dispatch.eval_1(Fractal::Mandelbrot, p, max_iterations, || false).unwrap());
        assert_eq!(
          dispatch.eval_4(Fractal::Mandelbrot, batch, max_iterations, || false),
          Some(expected_mandelbrot)
        );

        let expected_julia =
          batch.map(|p| dispatch.eval_1(julia_fractal, p, max_iterations, || false).unwrap());
        assert_eq!(
          dispatch.eval_4(julia_fractal, batch, max_iterations, || false),
          Some(expected_julia)
        );
      }
    }
  }
}

#[test]
fn simd_mandelbrot_4_matches_julia_at_origin() {
  let batch =
    [Point::new(0.0, 0.0), Point::new(2.5, 0.0), Point::new(0.5, 0.5), Point::new(-0.75, 0.1)];
  for dispatch in tested_dispatches() {
    for max_iterations in [0, 1, 2, 10, 256] {
      let mandelbrot =
        dispatch.eval_4(Fractal::Mandelbrot, batch, max_iterations, || false).unwrap();
      let julia_origin = batch.map(|c| {
        dispatch
          .eval_1(
            Fractal::Julia { julia: Julia { c } },
            Point::new(0.0, 0.0),
            max_iterations,
            || false,
          )
          .unwrap()
      });
      assert_eq!(mandelbrot, julia_origin);
    }
  }
}

#[test]
fn simd_interrupt_polling_aborts_cleanly_in_chunks() {
  let cusp = Point::new(0.25 + 1.0e-10, 0.0);
  let mandelbrot_batch = [Point::new(2.5, 0.0), cusp, Point::new(0.0, 0.0), Point::new(0.5, 0.5)];
  let julia_fractal = Fractal::Julia { julia: Julia { c: cusp } };
  let julia_batch =
    [Point::new(3.0, 0.0), Point::new(0.0, 0.0), Point::new(0.5, 0.5), Point::new(2.0, 0.0)];

  for dispatch in tested_dispatches() {
    let mut mandelbrot_polls = 0_u32;
    let mandelbrot_aborted = dispatch.eval_4(Fractal::Mandelbrot, mandelbrot_batch, 20_000, || {
      mandelbrot_polls += 1;
      mandelbrot_polls == 2
    });
    assert_eq!(mandelbrot_aborted, None);
    assert_eq!(mandelbrot_polls, 2);

    let mut julia_polls = 0_u32;
    let julia_aborted = dispatch.eval_4(julia_fractal, julia_batch, 20_000, || {
      julia_polls += 1;
      julia_polls == 2
    });
    assert_eq!(julia_aborted, None);
    assert_eq!(julia_polls, 2);
  }
}

#[cfg(not(miri))]
fn simd_coord_strategy() -> impl Strategy<Value = f64> {
  prop_oneof![
    -2.5_f64..=2.5,
    Just(f64::NAN),
    Just(f64::INFINITY),
    Just(f64::NEG_INFINITY),
    Just(-2.0),
    Just(0.0),
  ]
}

#[cfg(not(miri))]
fn simd_point_strategy() -> impl Strategy<Value = Point<f64>> {
  (simd_coord_strategy(), simd_coord_strategy()).prop_map(|(x, y)| Point::new(x, y))
}

#[cfg(not(miri))]
proptest! {
  #![proptest_config(ProptestConfig::with_cases(24))]

  #[test]
  fn prop_simd_eval_4_matches_eval_1_bit_exact_on_mixed_lanes(
    batch in prop::array::uniform4(simd_point_strategy()),
    julia_c in (-2.0_f64..=2.0, -2.0_f64..=2.0).prop_map(|(x, y)| Point::new(x, y)),
    max_iterations in 0_u32..=128,
  ) {
    let julia = Fractal::Julia { julia: Julia { c: julia_c } };
    for dispatch in tested_dispatches() {
      let expected_m =
        batch.map(|p| dispatch.eval_1(Fractal::Mandelbrot, p, max_iterations, || false).unwrap());
      prop_assert_eq!(
        dispatch.eval_4(Fractal::Mandelbrot, batch, max_iterations, || false),
        Some(expected_m)
      );

      let expected_j =
        batch.map(|p| dispatch.eval_1(julia, p, max_iterations, || false).unwrap());
      prop_assert_eq!(
        dispatch.eval_4(julia, batch, max_iterations, || false),
        Some(expected_j)
      );
    }
  }
}
