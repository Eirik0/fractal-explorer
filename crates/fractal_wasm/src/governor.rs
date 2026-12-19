//! Dynamic WebAssembly linear-memory pixel governor preventing `panic = "abort"` OOM traps under
//! constrained mobile heaps (such as `256 MiB` iOS Safari).

#![forbid(unsafe_code)]

use fractal_state::wire::MAX_IMAGE_PIXELS;

const WASM_PAGE_BYTES: u64 = 65_536;
const BYTES_PER_GOVERNED_PIXEL: u64 = 32;
const PIXELS_PER_WASM_PAGE: u64 = WASM_PAGE_BYTES / BYTES_PER_GOVERNED_PIXEL;
const MIN_WASM_PAGES: u32 = 256;

/// Derives the maximum safe backing-store pixel count (`1/32` of negotiated `WebAssembly.Memory`
/// byte ceiling, clamped to `1..=MAX_IMAGE_PIXELS`).
#[must_use]
pub(crate) fn governed_max_pixels(max_pages: u32) -> u64 {
  let effective_pages = if max_pages == 0 { MIN_WASM_PAGES } else { max_pages };
  u64::from(effective_pages).saturating_mul(PIXELS_PER_WASM_PAGE).min(MAX_IMAGE_PIXELS)
}

#[cfg(test)]
#[path = "governor_test.rs"]
mod tests;
