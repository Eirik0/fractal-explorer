// cSpell:words fmadd movemask

#![forbid(unsafe_code)]

use std::arch::x86_64::{
  __m256d,
  _CMP_EQ_OQ,
  _CMP_LT_OQ,
  _mm256_add_pd,
  _mm256_and_pd,
  _mm256_cmp_pd,
  _mm256_fmadd_pd,
  _mm256_movemask_pd,
  _mm256_mul_pd,
  _mm256_set_pd,
  _mm256_set1_pd,
  _mm256_sub_pd,
};

use fractal_core::Point;

use super::lanes::record_lanes;
use crate::fractals::model::{INTERRUPT_POLL_INTERVAL, Julia};

#[derive(Clone, Copy)]
struct Avx2Init {
  cx: __m256d,
  cy: __m256d,
  x: __m256d,
  y: __m256d,
  start_iter: u32,
  active: u32,
}

#[target_feature(enable = "avx2,fma")]
pub(super) fn mandelbrot_4(
  points: [Point<f64>; 4],
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 4]> {
  if max_iterations == 0 {
    return Some([0; 4]);
  }
  let cx = _mm256_set_pd(points[3].x, points[2].x, points[1].x, points[0].x);
  let cy = _mm256_set_pd(points[3].y, points[2].y, points[1].y, points[0].y);
  let y_sq = _mm256_mul_pd(cy, cy);
  let x_shifted = _mm256_sub_pd(cx, _mm256_set1_pd(0.25));
  let q = _mm256_fmadd_pd(x_shifted, x_shifted, y_sq);
  let cardioid_lhs = _mm256_mul_pd(q, _mm256_add_pd(q, x_shifted));
  let cardioid_rhs = _mm256_mul_pd(_mm256_set1_pd(0.25), y_sq);
  let in_cardioid = movemask(_mm256_cmp_pd::<_CMP_LT_OQ>(cardioid_lhs, cardioid_rhs));
  let bulb_x = _mm256_add_pd(cx, _mm256_set1_pd(1.0));
  let bulb_lhs = _mm256_fmadd_pd(bulb_x, bulb_x, y_sq);
  let in_bulb = movemask(_mm256_cmp_pd::<_CMP_LT_OQ>(bulb_lhs, _mm256_set1_pd(0.0625)));
  let active = 0b1111_u32 & !(in_cardioid | in_bulb);
  if active == 0 {
    return Some([max_iterations; 4]);
  }
  iterate_avx2_4(
    Avx2Init { cx, cy, x: cx, y: cy, start_iter: 1, active },
    max_iterations,
    should_interrupt,
  )
}

#[target_feature(enable = "avx2,fma")]
pub(super) fn julia_4(
  julia: Julia,
  points: [Point<f64>; 4],
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 4]> {
  let cx = _mm256_set1_pd(julia.c.x);
  let cy = _mm256_set1_pd(julia.c.y);
  let x = _mm256_set_pd(points[3].x, points[2].x, points[1].x, points[0].x);
  let y = _mm256_set_pd(points[3].y, points[2].y, points[1].y, points[0].y);
  iterate_avx2_4(
    Avx2Init { cx, cy, x, y, start_iter: 0, active: 0b1111 },
    max_iterations,
    should_interrupt,
  )
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn iterate_avx2_4(
  init: Avx2Init,
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 4]> {
  let mut results = [max_iterations; 4];
  let four = _mm256_set1_pd(4.0);
  let (mut x, mut y) = (init.x, init.y);
  let (mut x_sq, mut y_sq) = (_mm256_mul_pd(x, x), _mm256_mul_pd(y, y));
  let mut iterations = init.start_iter;
  let initial_inside =
    movemask(_mm256_cmp_pd::<_CMP_LT_OQ>(_mm256_add_pd(x_sq, y_sq), four)) & init.active;
  record_lanes(&mut results, init.active & !initial_inside, iterations);
  let mut active = initial_inside;

  let (mut tortoise_x, mut tortoise_y) = (x, y);
  let (mut interval, mut countdown) = (1_u32, 1_u32);

  while active != 0 && iterations < max_iterations {
    let chunk_end = iterations.saturating_add(INTERRUPT_POLL_INTERVAL).min(max_iterations);
    while active != 0 && iterations < chunk_end {
      let two_x = _mm256_add_pd(x, x);
      let next_x = _mm256_add_pd(_mm256_sub_pd(x_sq, y_sq), init.cx);
      let next_y = _mm256_fmadd_pd(two_x, y, init.cy);
      x = next_x;
      y = next_y;

      let eq_x = _mm256_cmp_pd::<_CMP_EQ_OQ>(x, tortoise_x);
      let eq_y = _mm256_cmp_pd::<_CMP_EQ_OQ>(y, tortoise_y);
      active &= !movemask(_mm256_and_pd(eq_x, eq_y));

      countdown -= 1;
      if countdown == 0 {
        interval = interval.saturating_mul(2);
        countdown = interval;
        tortoise_x = x;
        tortoise_y = y;
      }

      x_sq = _mm256_mul_pd(x, x);
      y_sq = _mm256_mul_pd(y, y);
      iterations += 1;

      let inside = movemask(_mm256_cmp_pd::<_CMP_LT_OQ>(_mm256_add_pd(x_sq, y_sq), four)) & active;
      let escaped = active & !inside;
      if escaped != 0 {
        record_lanes(&mut results, escaped, iterations);
        active = inside;
      }
    }
    if active != 0 && iterations < max_iterations && should_interrupt() {
      return None;
    }
  }

  Some(results)
}

#[inline]
#[target_feature(enable = "avx2,fma")]
fn movemask(cmp: __m256d) -> u32 {
  #[expect(clippy::cast_sign_loss, reason = "_mm256_movemask_pd sets only bits 0..=3")]
  (_mm256_movemask_pd(cmp) as u32)
}
