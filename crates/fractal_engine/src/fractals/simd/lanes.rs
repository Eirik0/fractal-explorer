#![forbid(unsafe_code)]

#[inline]
pub(super) fn record_lanes<const N: usize>(results: &mut [u32; N], mut mask: u32, value: u32) {
  while mask != 0 {
    let lane = mask.trailing_zeros() as usize;
    results[lane] = value;
    mask &= mask - 1;
  }
}
