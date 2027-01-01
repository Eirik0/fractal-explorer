# Domain Proofs C1: Lock-Free Tile Publication & Cooperative Interrupts

This document establishes the C++20/Rust atomic memory-ordering and cooperative scheduling
invariants referenced via `proof-ref:` anchors across `fractal_core` and `fractal_engine` (see
[`math_01_ieee754_and_kernels.md`](./math_01_ieee754_and_kernels.md) for IEEE-754 viewport bounds
and escape-time kernel proofs).

## Lock-Free Tile Release-Acquire Ordering

**Symbols:** `DirtyTile`, `DirtyTileBatch`, `SafeImage`, `SafeImageView` in
`crates/fractal_core/src/safe_image.rs`.

**Claim:** When worker threads write pixels through disjoint `SafeImageView` regions using
`Ordering::Relaxed` and publish `64x64` tile subsample steps and dirty bits through `DirtyTileBatch`
(`Ordering::Release`), any reader draining dirty tiles via `drain_dirty_tiles` (`Ordering::Acquire`)
or refreshing written tiles via `mark_written_dirty` observes tear-free, up-to-date RGBA pixels and
valid power-of-two subsample steps (`1..=64`) across every drained tile without locks, data races,
or stale-pose leaks—even when pixel zeroing is skipped on renders starting with pass `0` (`1/4096`,
`step == 64`).

**Proof:**

1. **Spatial disjointness (zero pixel write-write races):** `SafeImageView::split_horizontally` and
   `split_vertically` partition $[0, W) \times [0, H)$ into strictly disjoint half-open rectangles.
   During coarse passes (`step > 1`), partitions and work-stealing splits align strictly to
   `DIRTY_TILE_SIZE` (`64`), ensuring at most one worker owns any `64x64` tile during subsampling;
   within every active pass generation, at most one worker holds a `SafeImageView` covering index
   $p = y W + x$, so `buffer[p].store(rgba, Ordering::Relaxed)` has a unique writer per pass.

2. **Monotonic `tile_steps` publication & zero-clear `1/4096` safety:** Each `64x64` tile slot in
   `tile_steps` initializes to `UNWRITTEN_TILE_STEP` (`u8::MAX`). Exclusive buffer reuse via
   `Arc::get_mut` either wipes pixels and metadata (`clear`, when pass `0` is disabled) or resets
   only `dirty_tiles` and `tile_steps` (`reset_tile_metadata`, when pass `0` is enabled). After
   storing all pixels of a pixel or `step x step` block, `DirtyTileBatch` records tile $(t_x, t_y) =
   (x \gg 6, y \gg 6)$: on the first touch of a tile within a batch, `SafeImage::record_tile_step`
   checks `tile_steps[tile_index].load(Ordering::Relaxed) > step` and executes
   `tile_steps[tile_index].fetch_min(step, Ordering::Release)` (at most 7 atomic RMWs per tile
   across `64 -> 32 -> 16 -> 8 -> 4 -> 2 -> 1`, zero per-pixel atomics). Because pass `0` writes a
   full `64x64` block covering 100% of the clipped tile strictly before
   `record_tile_step(tile_index, 64)`, no tile transitions out of `UNWRITTEN_TILE_STEP` until every
   pixel in that tile belongs to the current render. `mark_written_dirty` loads
   `tile_steps[tile_index]` with `Ordering::Acquire` and only sets dirty bits
   (`fetch_or(..., Ordering::Release)`) for tiles `!= UNWRITTEN_TILE_STEP`, so mid-render reconnects
   never expose unwritten stale-pose pixels.

3. **Release-sequence synchronization on `dirty_tiles[w]`:** After updating
   `tile_steps[tile_index]`, `DirtyTileBatch` executes
   `dirty_tiles[w].fetch_or(mask, Ordering::Release)` on word switch, every `SAMPLES_FLUSH_STRIDE`
   (`64`) writes, explicit `flush()`, and `Drop` (covering `Cancel`, `Split`, and `Yield` exits).
   Under the C++20 / Rust atomic memory model, consecutive atomic read-modify-write operations
   (`fetch_or`) on `dirty_tiles[w]` form a continuous **release sequence** headed by each worker's
   `Release` RMW. When the frame encoder executes
   `let bits = dirty_tiles[w].swap(0, Ordering::Acquire)` and observes bit $b = 1$, that `Acquire`
   RMW synchronizes-with **every** `Release` `fetch_or` in the modification order since the previous
   `swap(0)`, establishing a strict happens-before chain:

   ```text
   buffer[p].store(Relaxed) -> tile_steps[tile_index].fetch_min(Release)
     -> dirty_tiles[w].fetch_or(Release) -> dirty_tiles[w].swap(0, Acquire)
     -> tile_steps[tile_index].load(Acquire) -> buffer[p].load(Relaxed)
   ```

   Therefore every pixel modification and subsample step recorded before the `swap(0)` is guaranteed
   visible to `drain_dirty_tiles` (merging only contiguous same-step tiles) and to the reader's
   subsequent `Relaxed` pixel loads in `append_rect_strided_le_bytes` / `SharedFrameSlot`. $\square$

## Cooperative Time-Slice Monotonic Progress

**Symbols:** `TaskControl::request_yield` in `crates/fractal_core/src/task_control.rs`;
`SampleCounter::record`, `TaskContext::check_or_trigger_interrupt`, `YieldBudget` in
`crates/fractal_engine/src/render/task/context.rs`.

**Claim:** Single-threaded cooperative time-slicing via `YieldBudget` makes strictly positive work
progress ($\ge 1$ sample or cell completed) on every slice—eliminating `0`-progress livelock even
when a single high-iteration pixel exceeds the slice budget—and never overwrites higher-priority
`Split` or `Cancel` commands.

**Proof:**

1. `SampleCounter` initializes `made_progress = false` when `RenderTask::run_with_budget` constructs
   `TaskContext::new` at slice start and sets `made_progress = true` only via
   `SampleCounter::record` (`TaskContext::record_samples(pixels, samples)`, $\text{samples} \ge 1$)
   after committing at least one pixel/cell result.
2. `check_or_trigger_interrupt` evaluates `budget.is_expired()` **only** when `made_progress.get()`
   is `true`. Hence at slice start (`made_progress == false`), an already-expired deadline cannot
   preempt the first pixel/cell evaluation; every `StepOutcome::Yield` decreases remaining task work
   strictly monotonically (`work_after < work_before`), guaranteeing finite termination.
3. `TaskControl::request_yield` executes a CAS loop on `TaskControl::state` (`AtomicU8`) that
   transitions any non-interrupted running state (`current < INTERRUPT_SPLIT`:
   `RUNNING_COARSE_LOCKED`, `RUNNING_FINE_READY`, or `RUNNING_SPLIT_WHEN_FINE`) to `INTERRUPT_YIELD`
   (`5`), guaranteeing `is_interrupted()` on return while preserving higher-priority
   `INTERRUPT_SPLIT` (`3`) and `INTERRUPT_CANCEL` (`4`) states (any cleared deferred split is
   re-armed by `RenderCoordinator::complete_worker(RenderResult::Yield)` via `schedule_splits()`).
   $\square$

## Deferred Split-When-Fine Handoff

**Symbols:** `SplitEligibility`,
`TaskControl::{arm_split_when_fine, enable_split, has_pending_split, split_eligibility}` in
`crates/fractal_core/src/task_control.rs`; `WorkerScheduler::schedule_splits` in
`crates/fractal_engine/src/render/coordinator/scheduler.rs`; `PassSampler::new` in
`crates/fractal_engine/src/render/task/sampler.rs`.

**Claim:** Encoding both coarse/fine split readiness and interrupt reasons inside a single
`TaskControl::state` (`AtomicU8`: `RUNNING_COARSE_LOCKED = 0`, `RUNNING_FINE_READY = 1`,
`RUNNING_SPLIT_WHEN_FINE = 2`, `INTERRUPT_SPLIT = 3`, `INTERRUPT_CANCEL = 4`, `INTERRUPT_YIELD = 5`)
and classifying tasks in a single atomic load (`split_eligibility`) guarantees that (a) concurrent
`schedule_splits()` and `enable_split()` always converge to `INTERRUPT_SPLIT` with zero lost splits,
(b) `has_pending_split()` never transiently observes `false` during promotion so
`active_count + splits_in_flight <= target_threads` holds unconditionally, and (c)
`INTERRUPT_CANCEL` is strictly terminal while hot-loop `is_interrupted()` executes a single
`Ordering::Relaxed` load.

**Proof:**

1. **Zero lost splits (single-load classification + single-variable modification order):**
   `WorkerScheduler::schedule_splits` classifies each active task via a single atomic load in
   `TaskControl::split_eligibility` (selecting `Ready` before `CoarseLocked`), dispatching
   `Ready -> request_split()` and `CoarseLocked -> arm_split_when_fine()`. Both
   `arm_split_when_fine()` and `enable_split()` execute compare-exchange loops on the same
   `AtomicU8` (`state`). By C++20/Rust modification-order coherence on a single atomic object, a
   concurrent `enable_split()` cannot drop a task between separate ready/coarse scans: whichever RMW
   succeeds first from `RUNNING_COARSE_LOCKED` moves `state` to either `RUNNING_SPLIT_WHEN_FINE` or
   `RUNNING_FINE_READY`, and the second thread's CAS observes the updated state and atomically
   transitions it to `INTERRUPT_SPLIT`.
2. **Thread-cap preservation (`active_count + splits_in_flight <= target_threads`):** Once
   `WorkerScheduler::schedule_splits` reserves an idle slot via `arm_split_when_fine()`, `state`
   becomes `RUNNING_SPLIT_WHEN_FINE` (or immediately `INTERRUPT_SPLIT`). Promotion upon entering
   `step == 1` (`PassSampler::new` -> `enable_split()`) performs the single atomic CAS
   `RUNNING_SPLIT_WHEN_FINE -> INTERRUPT_SPLIT`. Because `has_pending_split()` returns `true` for
   both states, no concurrent `schedule_splits()` call can ever observe
   `has_pending_split() == false` and double-book the reserved worker slot.
3. **Terminal `Cancel` dominance & zero hot-loop cost:** `request_cancel()` stores
   `INTERRUPT_CANCEL` (`4`), and every non-cancel mutator (`arm_split_when_fine`, `enable_split`,
   `request_split`, `request_yield`) leaves `INTERRUPT_CANCEL` unchanged. Inner escape-time loops
   (`is_interrupted()`, `check_interrupt()`) read only
   `state.load(Ordering::Relaxed) >= INTERRUPT_SPLIT`, adding zero extra loads or synchronization to
   pixel evaluation. $\square$

## Edge-Triggered Frame Wake Latch Dekker Ordering

**Symbols:** `FrameWakeLatch::{arm, disarm, trigger}` in `crates/fractal_engine/src/render/wake.rs`;
`FrameCursor::poll_with_wake` in `crates/fractal_engine/src/render/frame.rs`;
`PassSampler::{new, record_skipped_cells, sample_row_4, sample_row_pixel}` in
`crates/fractal_engine/src/render/task/sampler.rs`.

**Claim:** When the frame consumer registers its host waiter, arms `FrameWakeLatch`
(`armed.store(true, Release); fence(SeqCst)`), and polls `SafeImage::drain_dirty_tiles`
(`load(Relaxed)` zero-skip + `swap(0, Acquire)`) and `TaskControl::current_pass` (`load(Acquire)`),
and workers invoke `FrameWakeLatch::trigger` (`fence(SeqCst); armed.load`) after
`DirtyTileBatch::flush` (`fetch_or(..., Release)`) or `set_current_pass(..., Release)`, host waiter
registration happens-before any winning callback invocation, no dirty-tile flush or pass transition
can be both missed by `poll` and fail to fire the host wake callback, and at most one worker fires
the callback per armed edge.

**Proof:**

1. **Host registration happens-before callback execution (`Release` -> `AcqRel`):** `arm()` stores
   `true` with `Ordering::Release` strictly after host waiter registration (`Notified::enable()` or
   futex sequence read). Any winning worker executing `armed.swap(false, Ordering::AcqRel)` reads
   that `Release` store, establishing a `Release -> Acquire` synchronizes-with edge so the host
   waiter registration is visible to `callback` on weakly ordered architectures (ARM64).
2. **Zero lost wakes (C++20 `SeqCst` fence total order):** Suppose for contradiction that a consumer
   observes an empty `poll` (reading pre-flush `dirty_tiles` / `current_pass` values) while the
   flushing worker reads `armed == false` (pre-`arm()` value). Let $F_c$ denote the consumer's
   `fence(SeqCst)` in `FrameWakeLatch::arm` and $F_w$ denote the worker's `fence(SeqCst)` in
   `FrameWakeLatch::trigger`. All `SeqCst` fences lie in a single strict total order $S$:
   - If $F_w <_S F_c$, then by the C++20/Rust fence ordering rules (`[atomics.fences]`), the
     worker's prior atomic write (`fetch_or` / `set_current_pass`) precedes the consumer's
     subsequent atomic read (`dirty_tiles[w].load(Relaxed)` / `current_pass.load`) in modification
     order, so the non-zero bit cannot be skipped and contradicts an empty `poll`.
   - If $F_c <_S F_w$, then the consumer's prior `armed.store(true, Release)` precedes the worker's
     subsequent `armed.load(Relaxed)`, contradicting `armed == false`. Hence every flush or pass
     transition is either observed directly by `poll` or wakes the consumer via the host callback
     (`Notify::notify_waiters` or `FutexWord::bump_and_wake_one`).
3. **Zero wake storms (single-winner edge consumption):** Once `armed.load(Relaxed)` sees `true`,
   contending workers execute `armed.swap(false, Ordering::AcqRel)`. Atomic RMW serialization on
   `armed` guarantees strictly one thread observes `true` and executes `callback`, leaving `armed`
   `false` until the consumer next parks and calls `arm()`. $\square$

## Lossless Pan-Shift Published Clamping and Disjoint Strips

**Symbols:** `SafeImage::{new_shifted_from, shift_in_place}` in
`crates/fractal_core/src/safe_image.rs`; `ValidRects`, `decompose_exposed_regions` in
`crates/fractal_engine/src/render/valid_rects.rs`; `FrameState::rollback_last_publish` in
`crates/fractal_engine/src/render/frame.rs`; `SharedFrameSlot::drain_before_reallocate` in
`crates/fractal_wasm/src/frame_slot.rs`.

**Claim:** When an exact integer backing-pixel pan $(dx, dy)$ clamps `ValidRects` to passes actually
published on the client mirror (`restore_to_published` backed by `rollback_last_publish` when
`SharedFrameSlot::drain_before_reallocate` cancels an unread `READY` frame), shifts `SafeImage`
pixels with zeroed (`alpha = 0`) exposed margins and cleared dirty-tile bits (`shift_in_place` under
exclusive `Arc::get_mut` ownership or `new_shifted_from` when an asynchronous reader holds an
`Arc<SafeImage>` clone), locks straddling or step-unaligned preserved tiles to `tile_steps == 1`,
and schedules uncovered pixels via `decompose_exposed_regions`, then (a) no worker races with
preserved pixels or another worker, (b) no `64x64` coarse tile transmission can overwrite
higher-resolution preserved pixels, and (c) every client mirror applying the frame header's
`(surface_epoch, pan_x, pan_y)` shift before strided tile blits converges bit-for-bit to `SafeImage`
without re-transmitting cancelled refinement tiles across `valid_bounds`.

**Proof:**

1. **Exclusive shift & single-writer disjoint decomposition:** `RenderCoordinator::finish_batch`
   drains every active worker before shifting, so zero concurrent writers exist during
   `shift_in_place` or `new_shifted_from`. For each subsequent uniform-region stage from
   `ValidRects::next_stage`, `decompose_exposed_regions(viewport, Some(valid_rect))` computes the
   enclosing `64x64`-aligned box $B \supseteq V = \text{valid\_rect}$ and partitions
   $\text{viewport} \setminus V$ into two disjoint families:
   $\text{cropped\_regions}(\text{viewport}, B)$ (`64`-aligned bulk strips outside $B$, strictly
   disjoint from every preserved `64x64` tile) and $\text{cropped\_regions}(B, V)$ (`<= 63 px`
   fringe strips strictly inside $B \setminus V$). Because the two unions partition $\text{viewport}
   \setminus V$ with zero overlap, preserved pixels in $V$ are never touched by workers, and bulk
   strips retain full `64x64` single-writer ownership for coarse strided tiles.
2. **Zero coarse-step erosion on straddling perimeter tiles:** Any destination `64x64` tile $T$
   intersecting $V$ either lies strictly inside $V$ with $dx \equiv dy \equiv 0 \pmod{s_{\min}}$
   (preserving its exact subsample step $s_{\min}$) or straddles $\partial V$ / shifts off-grid
   (forcing `tile_steps[T] = 1`). Consequently, when a fringe worker in $B \setminus V$ writes a
   coarse `step > 1` block clipped to its `SafeImageView`, `DirtyTileBatch`'s monotonic
   `tile_steps[T].fetch_min(step)` preserves `tile_steps[T] == 1`, forcing exact per-pixel
   transmission of $T$ and guaranteeing strided decoding never smears coarse pixels over preserved
   pixels in $T \cap V$.
3. **Zero client/server mirror drift without dirty-tile bloat:** Before shifting, `finish_batch`
   reconstructs `ValidRects` via
   `restore_to_published(&valid_rects_baseline, published_completed_passes, size)` so any pass
   completed only in backend memory (or dropped when `SharedFrameSlot::drain_before_reallocate`
   cancels an unread `FRAME_SLOT_READY` frame and calls `FrameState::rollback_last_publish`) reverts
   to its pre-render `ValidRects` baseline. Clearing `dirty_tiles` during `shift_in_place` /
   `new_shifted_from` drops unpublished partial refinement writes cleanly while `ValidRects`
   guarantees every pixel not yet published to the client mirror at pass $p$ is rescheduled and
   transmitted on the shifted surface. Reconnects set `needs_full_sync`, disabling pan-shift reuse
   until the fresh client receives a full surface sync. $\square$
