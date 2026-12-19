// cSpell:words cpuid

#[cfg(target_arch = "x86_64")]
mod avx2_fma;
#[cfg(any(
  target_arch = "x86_64",
  all(target_arch = "aarch64", not(miri)),
  all(target_arch = "wasm32", target_feature = "simd128"),
))]
mod lanes;
#[cfg(all(target_arch = "aarch64", not(miri)))]
mod neon;
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod wasm_simd128;

use fractal_core::Point;

use super::model::{Fractal, Julia};
use super::scalar;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KernelKind {
  #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
  Scalar,
  #[cfg(target_arch = "x86_64")]
  Avx2Fma,
  #[cfg(all(target_arch = "aarch64", not(miri)))]
  Neon,
  #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
  WasmSimd128,
}

/// Runtime-selected escape-time kernel implementation.
///
/// Resolved once per render task so inner loops incur zero per-pixel feature detection while
/// preserving `0-ULP` parity between SIMD batches and single-pixel kernels (`Scanline`,
/// `FloodFill`, and `MarianiSilver`).
///
/// `proof-ref: math_01#hardware-fma-quarantine-and-cross-isa-bit-exactness`
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KernelDispatch(KernelKind);

impl KernelDispatch {
  #[must_use]
  #[cfg_attr(
    not(any(target_arch = "x86_64", all(target_arch = "aarch64", not(miri)))),
    expect(
      clippy::missing_const_for_fn,
      reason = "x86_64 and non-Miri aarch64 perform runtime CPU feature detection"
    )
  )]
  pub(crate) fn detect() -> Self {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma") {
      return Self(KernelKind::Avx2Fma);
    }
    #[cfg(all(target_arch = "aarch64", not(miri)))]
    if std::arch::is_aarch64_feature_detected!("neon") {
      return Self(KernelKind::Neon);
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
      Self(KernelKind::WasmSimd128)
    }
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    {
      Self(KernelKind::Scalar)
    }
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
      #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
      KernelKind::Scalar => scalar::mandelbrot_plain(c, max_iterations, should_interrupt),
      #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
      KernelKind::WasmSimd128 => scalar::mandelbrot_plain(c, max_iterations, should_interrupt),
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY:
        // - `KernelKind::Avx2Fma` is private and constructed only in `KernelDispatch::detect` after
        //   `is_x86_feature_detected!("avx2")` and `is_x86_feature_detected!("fma")` both returned
        //   `true` on this host CPU.
        unsafe {
          scalar::mandelbrot_fma(c, max_iterations, should_interrupt)
        }
      }
      #[cfg(all(target_arch = "aarch64", not(miri)))]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY:
        // - `KernelKind::Neon` is private and constructed only in `KernelDispatch::detect` after
        //   `is_aarch64_feature_detected!("neon")` returned `true` on this host CPU.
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
    should_interrupt: impl FnMut() -> bool,
  ) -> Option<[u32; 4]> {
    match self.0 {
      #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
      KernelKind::Scalar => {
        let mut should_interrupt = should_interrupt;
        let mut out = [0_u32; 4];
        for (slot, point) in out.iter_mut().zip(points) {
          *slot = scalar::mandelbrot_plain(point, max_iterations, &mut should_interrupt)?;
        }
        Some(out)
      }
      #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
      KernelKind::WasmSimd128 => {
        wasm_simd128::mandelbrot_4(points, max_iterations, should_interrupt)
      }
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY:
        // - `KernelKind::Avx2Fma` is private and constructed only in `KernelDispatch::detect` after
        //   `is_x86_feature_detected!("avx2")` and `is_x86_feature_detected!("fma")` both returned
        //   `true` on this host CPU.
        unsafe {
          avx2_fma::mandelbrot_4(points, max_iterations, should_interrupt)
        }
      }
      #[cfg(all(target_arch = "aarch64", not(miri)))]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY:
        // - `KernelKind::Neon` is private and constructed only in `KernelDispatch::detect` after
        //   `is_aarch64_feature_detected!("neon")` returned `true` on this host CPU.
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
      #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
      KernelKind::Scalar => scalar::julia_plain(julia_params, z, max_iterations, should_interrupt),
      #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
      KernelKind::WasmSimd128 => {
        scalar::julia_plain(julia_params, z, max_iterations, should_interrupt)
      }
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY:
        // - `KernelKind::Avx2Fma` is private and constructed only in `KernelDispatch::detect` after
        //   `is_x86_feature_detected!("avx2")` and `is_x86_feature_detected!("fma")` both returned
        //   `true` on this host CPU.
        unsafe {
          scalar::julia_fma(julia_params, z, max_iterations, should_interrupt)
        }
      }
      #[cfg(all(target_arch = "aarch64", not(miri)))]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY:
        // - `KernelKind::Neon` is private and constructed only in `KernelDispatch::detect` after
        //   `is_aarch64_feature_detected!("neon")` returned `true` on this host CPU.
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
    should_interrupt: impl FnMut() -> bool,
  ) -> Option<[u32; 4]> {
    match self.0 {
      #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
      KernelKind::Scalar => {
        let mut should_interrupt = should_interrupt;
        let mut out = [0_u32; 4];
        for (slot, point) in out.iter_mut().zip(points) {
          *slot = scalar::julia_plain(julia_params, point, max_iterations, &mut should_interrupt)?;
        }
        Some(out)
      }
      #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
      KernelKind::WasmSimd128 => {
        wasm_simd128::julia_4(julia_params, points, max_iterations, should_interrupt)
      }
      #[cfg(target_arch = "x86_64")]
      KernelKind::Avx2Fma => {
        #[expect(unsafe_code, reason = "runtime CPUID check verified AVX2 and FMA support")]
        // SAFETY:
        // - `KernelKind::Avx2Fma` is private and constructed only in `KernelDispatch::detect` after
        //   `is_x86_feature_detected!("avx2")` and `is_x86_feature_detected!("fma")` both returned
        //   `true` on this host CPU.
        unsafe {
          avx2_fma::julia_4(julia_params, points, max_iterations, should_interrupt)
        }
      }
      #[cfg(all(target_arch = "aarch64", not(miri)))]
      KernelKind::Neon => {
        #[expect(unsafe_code, reason = "runtime AArch64 feature check verified NEON support")]
        // SAFETY:
        // - `KernelKind::Neon` is private and constructed only in `KernelDispatch::detect` after
        //   `is_aarch64_feature_detected!("neon")` returned `true` on this host CPU.
        unsafe {
          neon::julia_4(julia_params, points, max_iterations, should_interrupt)
        }
      }
    }
  }
}

#[cfg(test)]
#[path = "simd_test.rs"]
mod tests;
