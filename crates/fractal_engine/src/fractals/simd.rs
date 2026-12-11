// cSpell:words cpuid

#[cfg(target_arch = "x86_64")]
mod avx2_fma;
#[cfg(target_arch = "aarch64")]
mod neon;

use fractal_core::Point;

use super::{Fractal, Julia, scalar};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KernelKind {
  Scalar,
  #[cfg(target_arch = "x86_64")]
  Avx2Fma,
  #[cfg(target_arch = "aarch64")]
  Neon,
}

/// Runtime-selected escape-time kernel implementation.
///
/// Resolved once per render task so inner loops incur zero per-pixel feature detection while
/// preserving bit-exact parity between SIMD batches and single-pixel kernels (`Scanline`,
/// `FloodFill`, and `MarianiSilver`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KernelDispatch(KernelKind);

impl KernelDispatch {
  pub(crate) fn detect() -> Self {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
      return Self(KernelKind::Avx2Fma);
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
      return Self(KernelKind::Neon);
    }
    Self(KernelKind::Scalar)
  }

  #[inline]
  pub(crate) fn eval_1(
    self,
    fractal: Fractal,
    p: Point<f64>,
    max_iterations: u32,
    should_interrupt: impl FnMut() -> bool,
  ) -> Option<u32> {
    match fractal {
      Fractal::Julia { julia } => self.julia_1(julia, p, max_iterations, should_interrupt),
      Fractal::Mandelbrot => self.mandelbrot_1(p, max_iterations, should_interrupt),
    }
  }

  #[inline]
  pub(crate) fn eval_4(
    self,
    fractal: Fractal,
    points: [Point<f64>; 4],
    max_iterations: u32,
    should_interrupt: impl FnMut() -> bool,
  ) -> Option<[u32; 4]> {
    match fractal {
      Fractal::Julia { julia } => self.julia_4(julia, points, max_iterations, should_interrupt),
      Fractal::Mandelbrot => self.mandelbrot_4(points, max_iterations, should_interrupt),
    }
  }

  #[inline]
  fn mandelbrot_1(
    self,
    c: Point<f64>,
    max_iterations: u32,
    should_interrupt: impl FnMut() -> bool,
  ) -> Option<u32> {
    match self.0 {
      KernelKind::Scalar => scalar::mandelbrot_plain(c, max_iterations, should_interrupt),
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY: `KernelKind::Avx2Fma` is private and constructed only after verifying `avx2` and
        // `fma` via `detect()`.
        unsafe {
          scalar::mandelbrot_fma(c, max_iterations, should_interrupt)
        }
      }
      #[cfg(target_arch = "aarch64")]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY: `KernelKind::Neon` is private and constructed only after verifying `neon` via
        // `detect()`.
        unsafe {
          scalar::mandelbrot_fma(c, max_iterations, should_interrupt)
        }
      }
    }
  }

  #[inline]
  fn mandelbrot_4(
    self,
    points: [Point<f64>; 4],
    max_iterations: u32,
    mut should_interrupt: impl FnMut() -> bool,
  ) -> Option<[u32; 4]> {
    match self.0 {
      KernelKind::Scalar => {
        let mut out = [0_u32; 4];
        for (slot, point) in out.iter_mut().zip(points) {
          *slot = scalar::mandelbrot_plain(point, max_iterations, &mut should_interrupt)?;
        }
        Some(out)
      }
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY: `KernelKind::Avx2Fma` is private and constructed only after verifying `avx2` and
        // `fma` via `detect()`.
        unsafe {
          avx2_fma::mandelbrot_4(points, max_iterations, should_interrupt)
        }
      }
      #[cfg(target_arch = "aarch64")]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY: `KernelKind::Neon` is private and constructed only after verifying `neon` via
        // `detect()`.
        unsafe {
          neon::mandelbrot_4(points, max_iterations, should_interrupt)
        }
      }
    }
  }

  #[inline]
  fn julia_1(
    self,
    julia_params: Julia,
    z: Point<f64>,
    max_iterations: u32,
    should_interrupt: impl FnMut() -> bool,
  ) -> Option<u32> {
    match self.0 {
      KernelKind::Scalar => scalar::julia_plain(julia_params, z, max_iterations, should_interrupt),
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY: `KernelKind::Avx2Fma` is private and constructed only after verifying `avx2` and
        // `fma` via `detect()`.
        unsafe {
          scalar::julia_fma(julia_params, z, max_iterations, should_interrupt)
        }
      }
      #[cfg(target_arch = "aarch64")]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY: `KernelKind::Neon` is private and constructed only after verifying `neon` via
        // `detect()`.
        unsafe {
          scalar::julia_fma(julia_params, z, max_iterations, should_interrupt)
        }
      }
    }
  }

  #[inline]
  fn julia_4(
    self,
    julia_params: Julia,
    points: [Point<f64>; 4],
    max_iterations: u32,
    mut should_interrupt: impl FnMut() -> bool,
  ) -> Option<[u32; 4]> {
    match self.0 {
      KernelKind::Scalar => {
        let mut out = [0_u32; 4];
        for (slot, point) in out.iter_mut().zip(points) {
          *slot = scalar::julia_plain(julia_params, point, max_iterations, &mut should_interrupt)?;
        }
        Some(out)
      }
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY: `KernelKind::Avx2Fma` is private and constructed only after verifying `avx2` and
        // `fma` via `detect()`.
        unsafe {
          avx2_fma::julia_4(julia_params, points, max_iterations, should_interrupt)
        }
      }
      #[cfg(target_arch = "aarch64")]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY: `KernelKind::Neon` is private and constructed only after verifying `neon` via
        // `detect()`.
        unsafe {
          neon::julia_4(julia_params, points, max_iterations, should_interrupt)
        }
      }
    }
  }
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[inline]
fn record_lanes<const N: usize>(results: &mut [u32; N], mut mask: u32, value: u32) {
  while mask != 0 {
    let lane = mask.trailing_zeros() as usize;
    results[lane] = value;
    mask &= mask - 1;
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_simd_batch_matches_single_kernel_across_mandelbrot_and_julia() {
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

    for dispatch in [KernelDispatch(KernelKind::Scalar), KernelDispatch::detect()] {
      for max_iterations in [0, 1, 2, 16, 256, 5_000] {
        for &batch in points.as_chunks::<4>().0 {
          let expected_mandelbrot = batch.map(|p| {
            dispatch.eval_1(Fractal::Mandelbrot, p, max_iterations, || false).expect("complete")
          });
          assert_eq!(
            dispatch.eval_4(Fractal::Mandelbrot, batch, max_iterations, || false),
            Some(expected_mandelbrot)
          );

          let expected_julia = batch.map(|p| {
            dispatch.eval_1(julia_fractal, p, max_iterations, || false).expect("complete")
          });
          assert_eq!(
            dispatch.eval_4(julia_fractal, batch, max_iterations, || false),
            Some(expected_julia)
          );
        }
      }
    }
  }

  #[test]
  fn test_simd_mandelbrot_4_matches_julia_at_origin() {
    let batch =
      [Point::new(0.0, 0.0), Point::new(2.5, 0.0), Point::new(0.5, 0.5), Point::new(-0.75, 0.1)];
    for dispatch in [KernelDispatch(KernelKind::Scalar), KernelDispatch::detect()] {
      for max_iterations in [0, 1, 2, 10, 256] {
        let mandelbrot =
          dispatch.eval_4(Fractal::Mandelbrot, batch, max_iterations, || false).expect("complete");
        let julia_origin = batch.map(|c| {
          dispatch
            .eval_1(
              Fractal::Julia { julia: Julia { c } },
              Point::new(0.0, 0.0),
              max_iterations,
              || false,
            )
            .expect("done")
        });
        assert_eq!(mandelbrot, julia_origin);
      }
    }
  }

  #[test]
  fn test_simd_interrupt_polling_aborts_cleanly_in_chunks() {
    let cusp = Point::new(0.25 + 1.0e-10, 0.0);
    let mandelbrot_batch = [Point::new(2.5, 0.0), cusp, Point::new(0.0, 0.0), Point::new(0.5, 0.5)];
    let julia_fractal = Fractal::Julia { julia: Julia { c: cusp } };
    let julia_batch =
      [Point::new(3.0, 0.0), Point::new(0.0, 0.0), Point::new(0.5, 0.5), Point::new(2.0, 0.0)];

    for dispatch in [KernelDispatch(KernelKind::Scalar), KernelDispatch::detect()] {
      let mut mandelbrot_polls = 0_u32;
      let mandelbrot_aborted =
        dispatch.eval_4(Fractal::Mandelbrot, mandelbrot_batch, 20_000, || {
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
}
