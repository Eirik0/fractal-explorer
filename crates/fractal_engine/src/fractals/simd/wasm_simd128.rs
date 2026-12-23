#![forbid(unsafe_code)]

use core::arch::wasm32::{
  f64x2,
  f64x2_add,
  f64x2_eq,
  f64x2_lt,
  f64x2_mul,
  f64x2_splat,
  f64x2_sub,
  u64x2_bitmask,
  v128,
  v128_and,
};

use fractal_core::Point;

use super::lanes::record_lanes;
use crate::fractals::model::{INTERRUPT_POLL_INTERVAL, Julia};

#[derive(Clone, Copy)]
struct WasmSimdInit {
  cx: v128,
  cy: v128,
  x: v128,
  y: v128,
  start_iter: u32,
  active: u32,
}

#[target_feature(enable = "simd128")]
pub(super) fn mandelbrot_4(
  points: [Point<f64>; 4],
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 4]> {
  let low = mandelbrot_2([points[0], points[1]], max_iterations, &mut should_interrupt)?;
  let high = mandelbrot_2([points[2], points[3]], max_iterations, &mut should_interrupt)?;
  Some([low[0], low[1], high[0], high[1]])
}

#[target_feature(enable = "simd128")]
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
#[target_feature(enable = "simd128")]
fn mandelbrot_2(
  points: [Point<f64>; 2],
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 2]> {
  if max_iterations == 0 {
    return Some([0; 2]);
  }
  let cx = f64x2(points[0].x, points[1].x);
  let cy = f64x2(points[0].y, points[1].y);
  let y_sq = f64x2_mul(cy, cy);
  let x_shifted = f64x2_sub(cx, f64x2_splat(0.25));
  let q = f64x2_add(f64x2_mul(x_shifted, x_shifted), y_sq);
  let cardioid_lhs = f64x2_mul(q, f64x2_add(q, x_shifted));
  let cardioid_rhs = f64x2_mul(f64x2_splat(0.25), y_sq);
  let in_cardioid = lane_mask(f64x2_lt(cardioid_lhs, cardioid_rhs));
  let bulb_x = f64x2_add(cx, f64x2_splat(1.0));
  let bulb_lhs = f64x2_add(f64x2_mul(bulb_x, bulb_x), y_sq);
  let in_bulb = lane_mask(f64x2_lt(bulb_lhs, f64x2_splat(0.0625)));
  let active = 0b11_u32 & !(in_cardioid | in_bulb);
  if active == 0 {
    return Some([max_iterations; 2]);
  }
  iterate_wasm_2(
    WasmSimdInit { cx, cy, x: cx, y: cy, start_iter: 1, active },
    max_iterations,
    should_interrupt,
  )
}

#[inline]
#[target_feature(enable = "simd128")]
fn julia_2(
  julia: Julia,
  points: [Point<f64>; 2],
  max_iterations: u32,
  should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 2]> {
  let cx = f64x2_splat(julia.c.x);
  let cy = f64x2_splat(julia.c.y);
  let x = f64x2(points[0].x, points[1].x);
  let y = f64x2(points[0].y, points[1].y);
  iterate_wasm_2(
    WasmSimdInit { cx, cy, x, y, start_iter: 0, active: 0b11 },
    max_iterations,
    should_interrupt,
  )
}

#[inline]
#[target_feature(enable = "simd128")]
fn iterate_wasm_2(
  init: WasmSimdInit,
  max_iterations: u32,
  mut should_interrupt: impl FnMut() -> bool,
) -> Option<[u32; 2]> {
  let mut results = [max_iterations; 2];
  let four = f64x2_splat(4.0);
  let (mut x, mut y) = (init.x, init.y);
  let (mut x_sq, mut y_sq) = (f64x2_mul(x, x), f64x2_mul(y, y));
  let mut iterations = init.start_iter;
  let initial_inside = lane_mask(f64x2_lt(f64x2_add(x_sq, y_sq), four)) & init.active;
  record_lanes(&mut results, init.active & !initial_inside, iterations);
  let mut active = initial_inside;

  let (mut tortoise_x, mut tortoise_y) = (x, y);
  let (mut interval, mut countdown) = (1_u32, 1_u32);

  while active != 0 && iterations < max_iterations {
    let chunk_end = iterations.saturating_add(INTERRUPT_POLL_INTERVAL).min(max_iterations);
    while active != 0 && iterations < chunk_end {
      let two_x = f64x2_add(x, x);
      let next_x = f64x2_add(f64x2_sub(x_sq, y_sq), init.cx);
      let next_y = f64x2_add(f64x2_mul(two_x, y), init.cy);
      x = next_x;
      y = next_y;

      let eq_x = f64x2_eq(x, tortoise_x);
      let eq_y = f64x2_eq(y, tortoise_y);
      active &= !lane_mask(v128_and(eq_x, eq_y));

      countdown -= 1;
      if countdown == 0 {
        interval = interval.saturating_mul(2);
        countdown = interval;
        tortoise_x = x;
        tortoise_y = y;
      }

      x_sq = f64x2_mul(x, x);
      y_sq = f64x2_mul(y, y);
      iterations += 1;

      let inside = lane_mask(f64x2_lt(f64x2_add(x_sq, y_sq), four)) & active;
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
#[target_feature(enable = "simd128")]
fn lane_mask(cmp: v128) -> u32 {
  u32::from(u64x2_bitmask(cmp))
}
