//! Zero-`wasm-bindgen` `extern "C"` WebAssembly host ABI exposing shared-memory rings, futex
//! doorbells, dynamic memory-governor budgets, multi-worker loops, and cooperative single-threaded
//! time slicing.

#![cfg_attr(not(test), warn(clippy::arithmetic_side_effects))]
#![cfg_attr(
  all(target_arch = "wasm32", target_feature = "atomics"),
  feature(stdarch_wasm_atomic_wait)
)]

pub mod abi;
mod command_ring;
mod frame_slot;
mod futex;
mod governor;
mod runtime;
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
mod worker_pool;

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
use std::alloc::{Layout, alloc_zeroed};
use std::num::NonZeroU32;
use std::sync::OnceLock;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicU64, Ordering};

use self::command_ring::{COMMAND_RING_CAPACITY, COMMAND_SLOT_MAX_BYTES};
use self::frame_slot::{MAX_FRAME_COMPLETED, MAX_FRAME_CURSORS, MAX_FRAME_SPLITS, MAX_FRAME_TILES};
use self::governor::governed_max_pixels;
use self::runtime::WasmRuntime;

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
const MAX_FFI_ALLOC_BYTES: usize = 16_777_216;

static RUNTIME: OnceLock<WasmRuntime> = OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
static FALLBACK_CLOCK_US: AtomicU64 = AtomicU64::new(0);

#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
#[link(wasm_import_module = "env")]
#[expect(
  unsafe_code,
  reason = "single-threaded Wasm imports monotonic microsecond performance.now() * 1000 clock"
)]
unsafe extern "C" {
  #[link_name = "nowMicros"]
  fn host_now_micros() -> f64;
}

/// Allocates a zero-initialized buffer of `size` bytes aligned to `align` inside Wasm linear memory
/// for secondary worker stacks and TLS blocks. Returns `0` on invalid layout or allocation failure.
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
#[unsafe(export_name = "allocAligned")]
#[must_use]
#[expect(
  unsafe_code,
  reason = "exports C ABI allocator for secondary Web Worker stack and TLS slabs"
)]
pub extern "C" fn alloc_aligned(size: usize, align: usize) -> usize {
  if size == 0 || size > MAX_FFI_ALLOC_BYTES {
    return 0;
  }
  let Ok(layout) = Layout::from_size_align(size, align) else {
    return 0;
  };
  // SAFETY:
  // - `size > 0` was verified above, satisfying `alloc_zeroed`'s non-zero layout precondition.
  // - Null return (`0`) is surfaced directly to the caller on OOM without dereferencing.
  unsafe { alloc_zeroed(layout) as usize }
}

/// Returns the governed backing-store pixel cap (`1..=MAX_IMAGE_PIXELS`) for a negotiated
/// `WebAssembly.Memory` page ceiling (`64 KiB` pages).
#[unsafe(export_name = "governedMaxPixels")]
#[must_use]
#[expect(unsafe_code, reason = "exports pure C ABI memory-governor pixel budget calculation")]
pub extern "C" fn governed_max_pixels_ffi(max_pages: u32) -> u32 {
  #[expect(
    clippy::cast_possible_truncation,
    reason = "governed_max_pixels clamps to 1..=MAX_IMAGE_PIXELS (33_554_432), which fits in u32"
  )]
  {
    governed_max_pixels(max_pages) as u32
  }
}

/// Returns the compile-time slot count of the shared-memory command ring.
#[unsafe(export_name = "commandRingCapacity")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI command-ring capacity constant")]
pub const extern "C" fn command_ring_capacity() -> u32 {
  #[expect(clippy::cast_possible_truncation, reason = "COMMAND_RING_CAPACITY == 64 fits in u32")]
  {
    COMMAND_RING_CAPACITY as u32
  }
}

/// Returns the maximum UTF-8 byte length per command-ring slot.
#[unsafe(export_name = "commandSlotMaxBytes")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI command-ring slot byte cap")]
pub const extern "C" fn command_slot_max_bytes() -> u32 {
  #[expect(
    clippy::cast_possible_truncation,
    reason = "COMMAND_SLOT_MAX_BYTES == 16_384 fits in u32"
  )]
  {
    COMMAND_SLOT_MAX_BYTES as u32
  }
}

/// Returns the maximum active worker-cursor entries stored in the shared frame descriptor.
#[unsafe(export_name = "frameMaxCursors")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI frame cursor capacity constant")]
pub const extern "C" fn frame_max_cursors() -> u32 {
  #[expect(clippy::cast_possible_truncation, reason = "MAX_FRAME_CURSORS == 128 fits in u32")]
  {
    MAX_FRAME_CURSORS as u32
  }
}

/// Returns the maximum split-line entries stored in the shared frame descriptor.
#[unsafe(export_name = "frameMaxSplits")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI frame split capacity constant")]
pub const extern "C" fn frame_max_splits() -> u32 {
  #[expect(clippy::cast_possible_truncation, reason = "MAX_FRAME_SPLITS == 256 fits in u32")]
  {
    MAX_FRAME_SPLITS as u32
  }
}

/// Returns the maximum completed-region entries stored in the shared frame descriptor.
#[unsafe(export_name = "frameMaxCompleted")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI frame completed-rect capacity constant")]
pub const extern "C" fn frame_max_completed() -> u32 {
  #[expect(clippy::cast_possible_truncation, reason = "MAX_FRAME_COMPLETED == 512 fits in u32")]
  {
    MAX_FRAME_COMPLETED as u32
  }
}

/// Returns the maximum dirty-tile entries stored in the shared frame descriptor.
#[unsafe(export_name = "frameMaxTiles")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI frame dirty-tile capacity constant")]
pub const extern "C" fn frame_max_tiles() -> u32 {
  #[expect(clippy::cast_possible_truncation, reason = "MAX_FRAME_TILES == 8_512 fits in u32")]
  {
    MAX_FRAME_TILES as u32
  }
}

/// Initializes the singleton `WasmRuntime` with `max_threads` (`>= 1`) and `max_pages`. Returns `1`
/// on first initialization and `0` if `max_threads == 0` or already initialized.
#[unsafe(export_name = "initRuntime")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI one-time WasmRuntime initializer")]
pub extern "C" fn init_runtime(max_threads: u32, max_pages: u32) -> u32 {
  let Some(non_zero_threads) = NonZeroU32::new(max_threads) else {
    return 0;
  };
  u32::from(RUNTIME.set(WasmRuntime::new(non_zero_threads, max_pages)).is_ok())
}

/// Returns the linear-memory byte offset of the serialized `ServerMessage::Init` UTF-8 JSON buffer
/// (`0` before `initRuntime`).
#[unsafe(export_name = "serverInitJsonPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI ServerInit UTF-8 buffer pointer")]
pub extern "C" fn server_init_json_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.server_init_json().as_ptr() as usize)
}

/// Returns the byte length of the serialized `ServerMessage::Init` UTF-8 JSON buffer (`0` before
/// `initRuntime`).
#[unsafe(export_name = "serverInitJsonLen")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI ServerInit UTF-8 buffer length")]
pub extern "C" fn server_init_json_len() -> u32 {
  RUNTIME.get().map_or(0, |rt| u32::try_from(rt.server_init_json().len()).unwrap_or(0))
}

/// Returns the 4-byte-aligned linear-memory offset of the `i32` Coordinator futex doorbell (`0`
/// before `initRuntime`).
#[unsafe(export_name = "doorbellPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI Coordinator futex doorbell pointer")]
pub extern "C" fn doorbell_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.doorbell().as_i32_ptr() as usize)
}

/// Returns the 4-byte-aligned linear-memory offset of `CommandRing`'s `[write_idx, read_idx,
/// invalid_count]` `u32[3]` header (`0` before `initRuntime`).
#[unsafe(export_name = "commandRingHeaderPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI CommandRing header pointer")]
pub extern "C" fn command_ring_header_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.command_ring().header_ptr() as usize)
}

/// Returns the 4-byte-aligned linear-memory offset of `CommandRing`'s per-slot byte-length `u32`
/// array (`0` before `initRuntime`).
#[unsafe(export_name = "commandRingLengthsPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI CommandRing lengths pointer")]
pub extern "C" fn command_ring_lengths_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.command_ring().lengths_ptr() as usize)
}

/// Returns the linear-memory offset of `CommandRing`'s contiguous UTF-8 slot payload arena (`0`
/// before `initRuntime`).
#[unsafe(export_name = "commandRingBytesPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI CommandRing payload arena pointer")]
pub extern "C" fn command_ring_bytes_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.command_ring().bytes_ptr() as usize)
}

/// Returns the 4-byte-aligned linear-memory offset of `SharedFrameSlot`'s `[state, sent_seq,
/// acked_seq]` `u32[3]` control words (`0` before `initRuntime`).
#[unsafe(export_name = "frameSlotControlPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI SharedFrameSlot control pointer")]
pub extern "C" fn frame_slot_control_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.frame_slot().control_ptr() as usize)
}

/// Returns the 8-byte-aligned linear-memory offset of `SharedFrameSlot`'s `u32[20]` descriptor
/// header (`0` before `initRuntime`).
#[unsafe(export_name = "frameSlotHeaderPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI SharedFrameSlot descriptor header pointer")]
pub extern "C" fn frame_slot_header_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.frame_slot().header_ptr() as usize)
}

/// Returns the 4-byte-aligned linear-memory offset of `SharedFrameSlot`'s active-cursor `u32` pairs
/// (`0` before `initRuntime`).
#[unsafe(export_name = "frameSlotCursorsPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI SharedFrameSlot cursors pointer")]
pub extern "C" fn frame_slot_cursors_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.frame_slot().cursors_ptr() as usize)
}

/// Returns the 4-byte-aligned linear-memory offset of `SharedFrameSlot`'s split-line `u32` quads
/// (`0` before `initRuntime`).
#[unsafe(export_name = "frameSlotSplitsPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI SharedFrameSlot splits pointer")]
pub extern "C" fn frame_slot_splits_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.frame_slot().splits_ptr() as usize)
}

/// Returns the 4-byte-aligned linear-memory offset of `SharedFrameSlot`'s completed-rect `u32`
/// quads (`0` before `initRuntime`).
#[unsafe(export_name = "frameSlotCompletedPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI SharedFrameSlot completed-rectangles pointer")]
pub extern "C" fn frame_slot_completed_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.frame_slot().completed_ptr() as usize)
}

/// Returns the 4-byte-aligned linear-memory offset of `SharedFrameSlot`'s dirty-tile `u32` quads
/// (`0` before `initRuntime`).
#[unsafe(export_name = "frameSlotTilesPtr")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI SharedFrameSlot dirty-tiles pointer")]
pub extern "C" fn frame_slot_tiles_ptr() -> usize {
  RUNTIME.get().map_or(0, |rt| rt.frame_slot().tiles_ptr() as usize)
}

/// Runs the blocking Coordinator loop on the Coordinator Web Worker until `requestShutdown`.
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
#[unsafe(export_name = "runCoordinatorLoop")]
#[expect(unsafe_code, reason = "exports C ABI blocking Coordinator Web Worker loop")]
pub extern "C" fn run_coordinator_loop() {
  if let Some(rt) = RUNTIME.get() {
    rt.run_coordinator_loop();
  }
}

/// Runs the blocking Compute Worker loop for `worker_id` until `requestShutdown`.
#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
#[unsafe(export_name = "runWorkerLoop")]
#[expect(unsafe_code, reason = "exports C ABI blocking Compute Web Worker loop")]
pub extern "C" fn run_worker_loop(worker_id: u32) {
  if let Some(rt) = RUNTIME.get()
    && let Ok(id) = usize::try_from(worker_id)
  {
    rt.run_worker_loop(id);
  }
}

/// Executes one cooperative time slice (`budget_micros` deadline) in single-threaded fallback mode,
/// returning `0` (`Idle`), `1` (`PublishedIdle`), `2` (`Running`), or `3` (`PublishedRunning`).
#[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
#[unsafe(export_name = "stepCooperativeSlice")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI single-threaded cooperative render step")]
pub extern "C" fn step_cooperative_slice(budget_micros: u32) -> u32 {
  let Some(rt) = RUNTIME.get() else {
    return 0;
  };
  rt.step_cooperative_slice(budget_micros, &read_slice_clock_us) as u32
}

/// Records `acked_seq` from single-threaded `rAF` presentation and flushes any held pending frame
/// in `O(1)`, returning `1` when a new frame was published into `SharedFrameSlot` (`0` otherwise).
#[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
#[unsafe(export_name = "ackCooperativeFrame")]
#[must_use]
#[expect(unsafe_code, reason = "exports C ABI single-threaded rAF frame-ack and flush step")]
pub extern "C" fn ack_cooperative_frame(acked_seq: u32) -> u32 {
  RUNTIME.get().map_or(0, |rt| u32::from(rt.ack_cooperative_frame(acked_seq)))
}

/// Signals the Coordinator and all Compute Workers to exit cleanly without `worker.terminate()`.
#[unsafe(export_name = "requestShutdown")]
#[expect(unsafe_code, reason = "exports C ABI graceful worker-pool shutdown trigger")]
pub extern "C" fn request_shutdown() {
  if let Some(rt) = RUNTIME.get() {
    rt.request_shutdown();
  }
}

#[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
fn read_slice_clock_us() -> u64 {
  #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
  {
    #[expect(
      unsafe_code,
      reason = "calls side-effect-free host monotonic microsecond f64 clock import"
    )]
    // SAFETY:
    // - `host_now_micros` takes zero arguments, touches zero linear memory, and returns an `f64`.
    let raw = unsafe { host_now_micros() };
    sanitize_clock_micros(raw)
  }

  #[cfg(not(target_arch = "wasm32"))]
  {
    // Deterministic 500 us synthetic tick per clock poll on native test targets so FFI unit tests
    // yield deterministically without depending on wall-clock jitter or Miri clock shims.
    FALLBACK_CLOCK_US.fetch_add(500, Ordering::Relaxed)
  }
}

#[cfg(any(test, all(target_arch = "wasm32", not(target_feature = "atomics"))))]
const fn sanitize_clock_micros(raw: f64) -> u64 {
  if !raw.is_finite() {
    return 0;
  }
  #[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Rust saturating float-to-u64 cast maps negative values to 0 and overflow to u64::MAX"
  )]
  {
    raw as u64
  }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
