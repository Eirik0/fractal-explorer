// cSpell:words vaddq vandq vceqq vcltq vdupq vfmaq vgetq vmulq vsetq vsubq

#![forbid(unsafe_code)]

use std::arch::aarch64::{
  float64x2_t,
  uint64x2_t,
  vaddq_f64,
  vandq_u64,
  vceqq_f64,
  vcltq_f64,
  vdupq_n_f64,
  vfmaq_f64,
  vgetq_lane_u64,
  vmulq_f64,
  vsetq_lane_f64,
  vsubq_f64,
};

use fractal_core::Point;

use super::lanes::record_lanes;
use crate::fractals::model::{INTERRUPT_POLL_INTERVAL, Julia};

#[derive(Clone, Copy)]
struct NeonInit {
  cx: float64x2_t,
  cy: float64x2_t,
  x: float64x2_t,
  y: float64x2_t,
  start_iter: u32,
  active: u32,
}

#[target_feature(enable = "neon")]
pub(super) fn mandelbrot_4(
  points: [Point<f64>; 4],
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 4]> {
  let low = mandelbrot_2([points[0], points[1]], max_iterations, &mut should_interrupt)?;
  let high = mandelbrot_2([points[2], points[3]], max_iterations, &mut should_interrupt)?;
  Some([low[0], low[1], high[0], high[1]])
}

#[target_feature(enable = "neon")]
pub(super) fn julia_4(
  julia: Julia,
  points: [Point<f64>; 4],
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 4]> {
  let low = julia_2(julia, [points[0], points[1]], max_iterations, &mut should_interrupt)?;
  let high = julia_2(julia, [points[2], points[3]], max_iterations, &mut should_interrupt)?;
  Some([low[0], low[1], high[0], high[1]])
}

#[inline]
#[target_feature(enable = "neon")]
fn mandelbrot_2(
  points: [Point<f64>; 2],
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 2]> {
  if max_iterations == 0 {
    return Some([0; 2]);
  }
  let cx = pack_pair(points[0].x, points[1].x);
  let cy = pack_pair(points[0].y, points[1].y);
  let y_sq = vmulq_f64(cy, cy);
  let x_shifted = vsubq_f64(cx, vdupq_n_f64(0.25));
  let q = vfmaq_f64(y_sq, x_shifted, x_shifted);
  let cardioid_lhs = vmulq_f64(q, vaddq_f64(q, x_shifted));
  let cardioid_rhs = vmulq_f64(vdupq_n_f64(0.25), y_sq);
  let in_cardioid = lane_mask(vcltq_f64(cardioid_lhs, cardioid_rhs));
  let bulb_x = vaddq_f64(cx, vdupq_n_f64(1.0));
  let bulb_lhs = vfmaq_f64(y_sq, bulb_x, bulb_x);
  let in_bulb = lane_mask(vcltq_f64(bulb_lhs, vdupq_n_f64(0.0625)));
  let active = 0b11_u32 & !(in_cardioid | in_bulb);
  if active == 0 {
    return Some([max_iterations; 2]);
  }
  iterate_neon_2(
    NeonInit { cx, cy, x: cx, y: cy, start_iter: 1, active },
    max_iterations,
    should_interrupt,
  )
}

#[inline]
#[target_feature(enable = "neon")]
fn julia_2(
  julia: Julia,
  points: [Point<f64>; 2],
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 2]> {
  let cx = vdupq_n_f64(julia.c.x);
  let cy = vdupq_n_f64(julia.c.y);
  let x = pack_pair(points[0].x, points[1].x);
  let y = pack_pair(points[0].y, points[1].y);
  iterate_neon_2(
    NeonInit { cx, cy, x, y, start_iter: 0, active: 0b11 },
    max_iterations,
    should_interrupt,
  )
}

#[inline]
#[target_feature(enable = "neon")]
fn iterate_neon_2(
  init: NeonInit,
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 2]> {
  let mut results = [max_iterations; 2];
  let four = vdupq_n_f64(4.0);
  let (mut x, mut y) = (init.x, init.y);
  let (mut x_sq, mut y_sq) = (vmulq_f64(x, x), vmulq_f64(y, y));
  let mut iterations = init.start_iter;
  let initial_inside = lane_mask(vcltq_f64(vaddq_f64(x_sq, y_sq), four)) & init.active;
  record_lanes(&mut results, init.active & !initial_inside, iterations);
  let mut active = initial_inside;

  let (mut tortoise_x, mut tortoise_y) = (x, y);
  let (mut interval, mut countdown) = (1_u32, 1_u32);

  while active != 0 && iterations < max_iterations {
    let chunk_end = iterations.saturating_add(INTERRUPT_POLL_INTERVAL).min(max_iterations);
    while active != 0 && iterations < chunk_end {
      let two_x = vaddq_f64(x, x);
      let next_x = vaddq_f64(vsubq_f64(x_sq, y_sq), init.cx);
      let next_y = vfmaq_f64(init.cy, two_x, y);
      x = next_x;
      y = next_y;

      let eq_x = vceqq_f64(x, tortoise_x);
      let eq_y = vceqq_f64(y, tortoise_y);
      active &= !lane_mask(vandq_u64(eq_x, eq_y));

      countdown -= 1;
      if countdown == 0 {
        interval = interval.saturating_mul(2);
        countdown = interval;
        tortoise_x = x;
        tortoise_y = y;
      }

      x_sq = vmulq_f64(x, x);
      y_sq = vmulq_f64(y, y);
      iterations += 1;

      let inside = lane_mask(vcltq_f64(vaddq_f64(x_sq, y_sq), four)) & active;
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
#[target_feature(enable = "neon")]
fn lane_mask(cmp: uint64x2_t) -> u32 {
  u32::from(vgetq_lane_u64::<0>(cmp) != 0) | (u32::from(vgetq_lane_u64::<1>(cmp) != 0) << 1)
}

#[inline]
#[target_feature(enable = "neon")]
fn pack_pair(low: f64, high: f64) -> float64x2_t {
  vsetq_lane_f64::<1>(high, vdupq_n_f64(low))
}
