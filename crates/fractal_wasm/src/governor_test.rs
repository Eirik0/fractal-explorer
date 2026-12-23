#![forbid(unsafe_code)]

#[cfg(not(miri))]
use proptest::prelude::*;

use super::*;

#[test]
fn governed_max_pixels_matches_memory_negotiation_ladder() {
  // 256 MiB (4,096 pages) -> 8,388,608 px (~8.39 Mpx: covers 2x iPad Pro and 1x 4K).
  assert_eq!(governed_max_pixels(4_096), 8_388_608);
  // 512 MiB (8,192 pages) -> 16,777,216 px (~16.78 Mpx: covers 5K).
  assert_eq!(governed_max_pixels(8_192), 16_777_216);
  // 1 GiB (16,384 pages) and 2 GiB (32,768 pages) saturate at MAX_IMAGE_PIXELS (33,554_432 px).
  assert_eq!(governed_max_pixels(16_384), MAX_IMAGE_PIXELS);
  assert_eq!(governed_max_pixels(32_768), MAX_IMAGE_PIXELS);
  assert_eq!(governed_max_pixels(u32::MAX), MAX_IMAGE_PIXELS);
  // 0 falls back to MIN_WASM_PAGES (16 MiB -> 524,288 px); 1 page -> 2,048 px for miniature tests.
  assert_eq!(governed_max_pixels(0), 524_288);
  assert_eq!(governed_max_pixels(1), 2_048);
}

#[cfg(not(miri))]
proptest! {
  #![proptest_config(ProptestConfig::with_cases(48))]

  #[test]
  fn prop_governed_max_pixels_stays_monotonic_and_within_wire_ceiling(
    low_pages in 1_u32..=65_536,
    delta in 0_u32..=65_536,
  ) {
    let high_pages = low_pages.saturating_add(delta);
    let low_budget = governed_max_pixels(low_pages);
    let high_budget = governed_max_pixels(high_pages);
    prop_assert!(low_budget >= PIXELS_PER_WASM_PAGE);
    prop_assert!(high_budget >= low_budget);
    prop_assert!(high_budget <= MAX_IMAGE_PIXELS);
  }
}
