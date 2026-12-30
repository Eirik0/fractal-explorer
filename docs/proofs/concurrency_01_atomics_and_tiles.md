# Domain Proofs C1: Lock-Free Tile Publication & Cooperative Interrupts

This document establishes the C++20/Rust atomic memory-ordering and cooperative scheduling
invariants referenced via `proof-ref:` anchors across `fractal_core` and `fractal_engine` (see
[`math_01_ieee754_and_kernels.md`](./math_01_ieee754_and_kernels.md) for IEEE-754 viewport bounds
and escape-time kernel proofs).

## Lock-Free Tile Release-Acquire Ordering

**Symbols:** `DirtyTileBatch`, `SafeImage`, `SafeImageView` in
`crates/fractal_core/src/safe_image.rs`.

**Claim:** When worker threads write pixels through disjoint `SafeImageView` regions using
`Ordering::Relaxed` and publish `64x64` tile bits through `DirtyTileBatch` (`Ordering::Release`),
any reader draining dirty bits via `drain_dirty_tiles` (`Ordering::Acquire`) observes tear-free,
up-to-date RGBA pixels across every drained tile without locks or data races.

**Proof:**

1. **Spatial disjointness (zero pixel write-write races):** `SafeImageView::split_horizontally` and
   `split_vertically` partition $[0, W) \times [0, H)$ into strictly disjoint half-open rectangles.
   Within any active pass generation, at most one worker holds a `SafeImageView` covering index $p =
   y W + x$, so `buffer[p].store(rgba, Ordering::Relaxed)` has a unique writer per pass.

2. **Release-sequence synchronization on `dirty_tiles[w]`:** After storing `buffer[p]`, the worker
   marks tile $(t_x, t_y) = (x \gg 6, y \gg 6)$ in `DirtyTileBatch`, which executes
   `dirty_tiles[w].fetch_or(mask, Ordering::Release)` on word switch, every `SAMPLES_FLUSH_STRIDE`
   (`64`) writes, explicit `flush()`, and `Drop` (covering `Cancel`, `Split`, and `Yield` exits).
   Likewise, `mark_all_dirty` uses `fetch_or(mask, Ordering::Release)` rather than a plain `store`.

3. Under the C++20 / Rust atomic memory model, consecutive atomic read-modify-write operations
   (`fetch_or`) on `dirty_tiles[w]` form a continuous **release sequence** headed by each worker's
   `Release` RMW. When the frame encoder executes
   `let bits = dirty_tiles[w].swap(0, Ordering::Acquire)` and observes bit $b = 1$, that `Acquire`
   RMW synchronizes-with **every** `Release` `fetch_or` in the modification order since the previous
   `swap(0)`, establishing a strict happens-before chain:

   ```text
   buffer[p].store(Relaxed) -> fetch_or(Release) -> swap(0, Acquire) -> buffer[p].load(Relaxed)
   ```

   Therefore every pixel modification that set bit $b$ before the `swap(0)` is guaranteed visible to
   the reader's subsequent `Relaxed` pixel loads. $\square$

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
3. `TaskControl::request_yield` executes
   `interrupt_flag.compare_exchange(INTERRUPT_NONE, INTERRUPT_YIELD, Ordering::Relaxed, Ordering::Relaxed)`
   (`INTERRUPT_YIELD = 3`). If another thread or controller has already written `INTERRUPT_SPLIT`
   (`1`) or `INTERRUPT_CANCEL` (`2`), the CAS fails harmlessly and preserves the higher-priority
   state. $\square$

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
