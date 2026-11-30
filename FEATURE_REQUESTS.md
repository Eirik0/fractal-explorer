# Feature Requests & Roadmap

Planned engineering upgrades and product features for `fractal-explorer`, ordered in **recommended implementation sequence** so
each phase establishes the foundation needed by the next with minimal rework. Every phase preserves the repository's core
principles: mechanical sympathy on hot paths, zero unnecessary dependencies, strict unidirectional layering, and deterministic
verification.

---

## Phase 1 — Cargo Workspace Sub-Crates (Native `rustc`-Enforced Layering)

Split the single crate into a small Cargo workspace while the codebase is still compact so `rustc` enforces unidirectional
boundaries natively with zero custom source scanners and faster incremental builds for upcoming numerical and compiler crates.

- **Proposed crate DAG:**
  - `fractal_core` (`cartesian_space`, `palette`, `safe_image`, `thread_worker`) — zero external dependencies.
  - `fractal_engine` (`fractals`, `render`, and future `perturbation` / `formula` crates) — depends only on `fractal_core`
    (zero `serde`, `axum`, `tokio`, or `rust_embed`).
  - `fractal_server` (`main.rs`, `server/{api,assets,frame_encoder}.rs`) — thin HTTP/WebSocket binary crate.
- **Performance guardrails:** Enable workspace release LTO (`lto = "thin"` or `true`) and mark tiny cross-crate hot-path
  helpers (`CartesianSpace::transform_*`, `Palette::get_color`, `escape_time`) with `#[inline]`.
- **Tooling alignment:** Update `Makefile` and `.github/workflows/ci.yaml` to run `--workspace` Clippy and unit-test commands.

---

## Phase 2 — Cross-Language Wire Golden Vector & Release Benchmark Harness

Lock down the Rust/TypeScript binary frame contract and capture reproducible native throughput baselines before introducing
perturbation passes or the bytecode VM.

- **Shared binary frame golden vector:** Commit a small deterministic fixture verified identically by `server/frame_encoder.rs`
  in Rust and `worker/frame.decoder.ts` in Node so any header word-order, stride, or endianness drift fails `make check`
  immediately.
- **Zero-dependency Rust release benchmark (`examples/bench_render.rs`):** Run via `cargo run --release --example bench_render`
  (timed with `std::time::Instant`, excluded from `make check`) across fixed exterior, boundary, and interior Mandelbrot/Julia
  scenes to track `ms`, `Mpx/s`, and `ns/iter` across native kernels, perturbation passes, and bytecode VM runs.

---

## Phase 3 — UI/UX & Accessibility Polish

Improve interactive resilience, developer ergonomics, and keyboard accessibility before adding deep-zoom indicators and a
custom formula editor to the UI.

- **WebSocket auto-reconnect & status feedback:** Add exponential-backoff reconnect in `src/worker/client.worker.ts` (so
  restarting the Rust server during `make run-server-dev` recovers seamlessly without requiring F5), re-syncing viewport size
  without duplicating settings DOM controls, plus a subtle disconnected indicator.
- **ARIA & keyboard navigation:**
  - Wire `aria-expanded` and `aria-controls="settings-pane"` on `#settings-button` and close `#settings-pane` on `Escape`.
  - Add `role="tablist"`, `role="tab"`, `aria-selected`, and `role="tabpanel"` wiring to `.tabs-header`, `.tab-button`, and
    `.tab-content`.
  - Add `cursor: grab` / `cursor: grabbing` visual feedback on `#fractal-canvas` during pointer panning.
- **Optional client settings persistence:** Persist client-owned General and Overlay tab preferences (theme opacity/colors,
  HiDPI toggle, and render/split/completion indicator toggles) in `localStorage` so they survive browser reloads just like
  server-owned settings.

---

## Phase 4 — Arbitrary Deep Zoom via Perturbation Theory (Mandelbrot & Julia)

Break past the IEEE-754 `f64` mantissa precision floor (~10^-15 viewport width) for built-in Mandelbrot and Julia sets,
enabling smooth interactive deep zooms without per-pixel arbitrary-precision arithmetic.

- **High-precision reference orbits:** Compute an arbitrary-precision reference orbit `Z_n` once per render on the control
  plane (`Arc<ReferenceOrbit>`), polling `Interrupt::Cancel` so interactive panning/zooming never stalls.
- **Extended-range delta orbits (`f64` / `FloatExp`):** Evaluate cancellation-free delta recurrences
  (`2 * Z_n * dz + dz^2 + dc`, never `(Z_n + dz)^2 - Z_n^2`), switching seamlessly from `f64` to canonical `FloatExp` (`0` or
  `0.5 <= |m| < 1.0`) past `f64` exponent underflow (~10^-300).
- **Series approximation:** Skip early iterations across the viewport using validated truncation bounds before starting
  per-pixel delta iteration.
- **Glitch detection & dynamic rebasing:** Implement Pauldelbrot glitch detection and single-reference dynamic rebasing
  (`|Z_n + dz| < |dz|` rebases to `Z_0`, valid for unique-critical-point maps like `z^2 + c`), preserving monotonic
  `samples_remaining` work-stealing accounting.
- **Verification:** Always-on deterministic `16x16` deep-zoom oracle tests in `make check` (`< 2.0 s` debug `cargo test`) and
  release throughput comparisons against Phase 2's benchmark baseline.

---

## Phase 5 — Deterministic Formula Language, Symbolic Differentiation, & Bytecode VM

Allow users to type arbitrary complex fractal equations in the UI, compile them to near-native bytecode, prove interior
skipping soundness statically, and generalize Phase 4's perturbation engine to arbitrary AST-defined maps.

- **Front-end compiler pipeline (control-plane only):**
  - Lexer and Pratt parser producing a typed complex AST, returning structured parse/validation diagnostics over
    `ServerMessage` when a user formula is malformed.
  - Compile-time symbolic differentiation (`d/dz` for arbitrary Newton/Halley fractals and partial derivatives for perturbation
    and distance estimation) followed by algebraic simplification.
- **Static mathematical soundness analysis:**
  - Inspect the post-differentiation lowered map `F(z, c)` to prove whether it is a bivariate polynomial in `(z, c)` with
    `deg_z >= 2` and infinity bailout.
  - Enable `FloodFill` and `MarianiSilver` boundary-trace interior skipping **if and only if** that proof holds; automatically
    fall back to `Scanline` for meromorphic, non-analytic, or transcendental maps.
- **Optimizing bytecode compiler & zero-allocation VM:**
  - Lower the AST into compact bytecode evaluated by a flat, `Copy`, stack/register-resident VM with zero heap allocations on
    the hot path and branch-minimal NaN-safe bailout (`!(norm_sq < bailout_sq)`).
  - Preserve strict IEEE-754 `*` and `+` by default (`0-ULP` parity across `eval_ast == BytecodeVM == NativeKernel`), gating
    `mul_add` FMA contraction behind explicit `OptFlags { fuse_fma: bool }`.
- **Generalizing perturbation to arbitrary formulas:**
  - Use symbolic partial derivatives from the AST to derive cancellation-free delta recurrences and series-approximation
    coefficients for general user formulas.
  - Use critical-point analysis (`dF/dz = 0`) to select single-reference dynamic rebasing automatically for unique-critical-
    point maps, reserving multi-reference passes strictly for multi-critical ASTs.
- **UI integration & verification:** Add a custom formula input and diagnostic feedback inside the Fractal settings tab, backed
  by always-on differential oracle tests (`eval_ast == BytecodeVM == NativeKernel`) and dual-number / finite-difference
  derivative tests in `make check`.
