# Roadmap

Planned engineering upgrades and product milestones for `fractal-explorer`, ordered in **recommended
implementation sequence** so each phase establishes the foundation needed by downstream work with
minimal rework. Each active `Phase N` corresponds to the `0.N.x` release series (bumping
`[workspace.package].version` in `Cargo.toml` to `"0.N.0"` on the first PR of `Phase N`, with CI
stamping `v0.N.0`, `v0.N.1`, … sequentially). Every phase upholds the repository's core principles:
mechanical sympathy on hot paths, zero unnecessary dependencies, strict unidirectional layering, and
always-on deterministic verification. Unscheduled feature ideas, exploratory roadmaps, and workflow
concepts live in [`backlog.md`](backlog.md).

---

## Completed Phases

- [x] **Phase 1 — Live Bug Fixes, Build Hygiene, Localhost Security, & Automated Releases**
- [x] **Phase 2 — Multilayer Cargo Workspace, Hardware SIMD/FMA Dispatch, Two-Tier Tests, `tarski`
      `S0` Verifiers/LSP, Composite `tsc -b` UI Split, & `AppStateSnapshot` Reconciliation**

---

## Phase 3 — `fractal_wasm` GitHub Pages App, Dirty-Tile + Frame-Ack Streaming, & Benchmarks

Ship `fractal_wasm` on GitHub Pages early—so every phase from Phase 4 onward lands on desktop and
web simultaneously—while keeping `fractal_server`'s WebSocket transport lean via atomic dirty-tile
bitmasks and client frame-ack back-pressure.

- [x] **Shared-memory `fractal_wasm` & GitHub Pages PWA (`src/web/`):**
  - Compile `fractal_wasm` (`wasm32-unknown-unknown` via pinned `nightly-YYYY-MM-DD`
    `-Z build-std=std,panic_abort`) using per-invocation target feature flags and isolated target
    directories for **both** the threaded `+atomics,+bulk-memory,+mutable-globals,+simd128` `.wasm`
    and the cooperative time-sliced (`StepOutcome::Yield` every ~`8–12 ms`) single-worker non-atomic
    `.wasm` fallback (active on first-visit pre-SW loads, `Shift+Reload`, Firefox Private Browsing,
    and restricted WebViews, with a clear UI status note when `Threads` is locked to `1`).
  - Serve Safari-compatible cross-origin isolation headers (`same-origin` opener and `require-corp`
    isolation) in `fractal_server`, `vite.config.ts`, and a root-scope `./sw.js` compiled from
    `sw.ts` (`ServiceWorkerGlobalScope`, network pass-through, guarding
    `request.cache === "only-if-cached" && request.mode !== "same-origin"` for DevTools and
    `Shift+Reload` loops).
  - Drive the blocking `Coordinator Worker` (reusing `fractal_engine::render::RenderCoordinator` for
    identical work stealing and burst coalescing) via a shared-memory command ring and
    `Atomics.notify` (never starving JS `onmessage`), initialize raw Wasm worker `__stack_pointer`
    and `__wasm_init_tls` _before_ calling any Rust `extern "C"` entrypoint (using static `.js`
    worker assets for `worker-src 'self'` CSP and never calling `worker.terminate()`), refresh
    `Uint32Array(memory.buffer)` views after `memory.grow`, negotiate `WebAssembly.Memory`
    (`2 GiB -> 1 GiB -> 512 MiB -> 256 MiB`) paired with a **dynamic Wasm memory governor** (capping
    default backing-store pixels/DPR and dropping old buffers _before_ allocating replacements on
    `Resize` so `256 MiB` iOS Safari never OOM-aborts), wire `build-page-release` /
    `build-page-dev`, `run-page-release *args` (`alias page := run-page-release`), and
    `run-page-dev *args` (`alias page-dev := run-page-dev`) in `justfile`, and publish serialized
    GitHub Pages releases (handling initial zero-tag deployments).
- [x] **Shared binary frame golden vector + `64x64` dirty-tile bitmask & frame-ack streaming
      (`fractal_server` <-> `src/server/`):**
  - Commit a shared deterministic binary frame fixture verified by
    `fractal_state/src/frame_codec.rs` and `frame_decoder.ts` in `just check`, and embed
    `(acknowledged_seq, pass_index, viewport_pose)` in the frame header to anchor Phase 4
    reprojection.
  - Stream **only modified `64x64` pixel tiles** tracked by `SafeImage`'s `1 KiB` atomic dirty
    bitmask (**skipping RLE and per-connection `prev_pixels` shadow-buffer bloat**), replace blind
    `33 ms` polling with **`1`-in-flight client `rAF` frame-ack back-pressure** (scaling smoothly up
    to 120–240 Hz while auto-throttling 4K/8K transfers cleanly), and merge sparse dirty tiles into
    horizontal `putImageData` strips (falling back to a bounding-box upload when `>= 50%` of tiles
    are dirty).
- [x] **Zero-dependency Rust release benchmark (`examples/bench_render.rs`), automated symbol
      checks, & dual-host skill sync:**
  - Time canonical exterior, boundary, and interior scenes with `std::time::Instant` outside
    `just check` to track `ms`, `Mpx/s`, `ns/iter`, and dirty-tile encode throughput, extending
    automated unstripped release-symbol checks (`CARGO_PROFILE_RELEASE_STRIP=none`) across baseline
    non-FMA `x86_64` and unstripped `wasm32-unknown-unknown` `.wasm` function symbols to confirm
    zero software `libm::fma` linkage.
  - Update `wire-protocol-and-fractals/SKILL.md` and `.agents/review_overlay.md` so every new
    fractal or setting wires across **both** `fractal_server` (dirty-tile/frame-ack WS) and
    `fractal_wasm` (shared-memory command ring, `__stack_pointer` / `__wasm_init_tls` init order,
    zero `worker.terminate()`, `StepOutcome::Yield`, and `256 MiB` memory governing).

---

## Phase 3c — Pre-Phase 4 Consolidation: Overlays, Reconnect, & Web Worker Scaling

Upgrade render telemetry, stabilize desktop reconnect, and tune browser worker startup ahead of
Phase 4's double-buffered reprojection and HUD overhaul.

- [x] **Uncapped worker-attributed overlay telemetry & rich Overlay controls:**
  - Replaced `SplitLine` and fixed `MAX_FRAME_*` truncation caps with `ActiveWorker` (`worker_id`,
    `pass_index`, `task_id`, `bounds`, `cursor`) and `OverlayRect` (`worker_id`, `pass_index`,
    `bounds`) across `FrameState` (`render/frame.rs`), `RenderCoordinator`, `frame_codec.rs`
    (`ACTIVE_WORKER_WORDS = 8`, `OVERLAY_RECT_WORDS = 5`, `pack_worker_pass`), and
    `fractal_wasm::frame_slot` (`SharedFrameSlot` reusable growable `Vec<AtomicU32>` telemetry
    buffers exposed via dynamic linear-memory byte offsets in `FRAME_SLOT_HEADER_WORDS = 23` under
    `#![forbid(unsafe_code)]`).
  - Upgraded `OverlayRenderer` (`core_worker/overlay/{state,renderer,palette}.ts`) and the `Overlay`
    tab (`core_dom/settings/overlay.ts`) with Active Regions (auto-hiding `T# · Pass` corner
    badges), discrete child-rect Splits, Completions, scanline-wrap-aware & `task_id`-gated tapered
    Cursor Trails, `Monochrome` / `By Thread` / `By Pass` color modes, and a `0–2000 ms` Fade
    Duration slider (defaulting to `0 ms` under `prefers-reduced-motion: reduce`, with classic
    monochrome defaults on launch).
- [x] **Idempotent desktop reconnect, `CloseFrame(4000)` preemption, & live status pill:**
  - Updated `fractal_server` to flush explicit `CloseFrame(4000, "Superseded by another tab")` when
    a newer tab preempts an active session, and refactored
    `src/server/{connection_controller,main}.ts` and `src/server/workers/{client,client_api}.ts` so
    superseded tabs pause immediately and reclaim on window focus, `hidden -> visible`, or click,
    while unexpected closes run bounded visible-only exponential backoff and replay the cached
    `CLIENT_RESIZE` on `ServerInit` reconciliation without DOM duplication.
  - Added a live contextual bottom-left `.status-pill` (`createActionStatusPill` in
    `core_dom/status_pill_dom.ts`) with distinct paused/reconnecting/disconnected states, inline
    Reconnect/Retry actions, `300 ms` flash-debounce on transient disconnects, and auto-hide on
    `ServerInit`.
- [x] **Browser active worker-count benchmark & lazy high-water compute worker spawning:**
  - Benchmarked `fractal_wasm_threaded.wasm` across `8..64` workers on a 64-core V8 host, confirming
    `3/4 * maxThreads` (`48` threads) delivers ~`2x` faster heavy renders and crosses `< 16.6 ms` 60
    Hz on 720p FloodFill (falsifying a `16`-thread cap).
  - Kept the `3/4 * maxThreads` active default while switching `RenderCoordinator` to ascending
    lowest-slot (`0..thread_count - 1`) worker allocation and booting `src/web/` with only
    `initialThreadCount` compute slabs/workers—lazily allocating and spawning delta compute workers
    (`WEB_SPAWN_COMPUTE_WORKERS`) only when the user raises the `Threads` slider past the current
    high-water mark.

---

## Phase 3d — Pre-3d `S0` Hardening, Ubiquitous Domain Language, & Identifier Hygiene

Land the pure-`S0` verification and CI hardening follow-up PR ahead of `S1` domain sweeps, then
establish a clean, accurate domain vocabulary across code, docs, and `cspell` dictionaries ahead of
Phase 4–10's expanding math, shading, and formula surfaces.

- [x] **Pre-Phase 3d `S0` Verification & CI Hardening (Dedicated Pure-`S0` PR — zero `S1` runtime
      edits):**
  - **Portable `doc-path-parity` (`tarski_core`):** Verified repo-rooted inline-code file paths in
    `AGENTS.md`, `README.md`, `.agents/`, and `docs/` against `RepoVfs` in both `check_vfs_raw` and
    `check_file` (exempting `backlog.md`, unchecked `- [ ]` roadmap items, globs/placeholders,
    ignored build directories, and code blocks), plus native `review-specialist-overlap` pairwise
    disjointness checks in `manifest_freshness.rs`.
  - **Production TS dead-export detection (`check-lint-ts` + `tarski_core`):** Enabled
    `npx knip --production` alongside `npx knip` with `!` production entry markers, native
    `knip-contract-parity` enforcement in `manifest_freshness.rs` + `tarski_lsp`, and
    `"ignoreExportsUsedInFile": true`.
  - **Rust test-only visibility & dependency checks (`tarski_core`):** Added `rust-test-only-pub`
    (flagging top-level `pub(crate)`/`pub(super)` items with zero production callers outside the
    defining module and zero transitive signature exposure via a shared macro-token-aware scanner
    under `rust_graph/scan.rs`, unified with `rust-mod-cycle`) and `rust-test-only-dep` across `S0`
    and `S1` `Cargo.toml` `[dependencies]` and `[build-dependencies]`.
  - **CI permission & linter-config trigger parity (`tools/ci/{config,generator}.py`):** Enforced
    GitHub workflow action-permission parity (`configure-pages` -> `pages: read`, `deploy-pages` ->
    `pages: write` and `id-token: write`, least-privilege read-only legs, and release/tag mutations)
    in `tools/ci/generator.py` and exact root linter-config trigger parity (including `.tombi.toml`
    and `.cspell.json` -> `check-spelling`) in `tools/ci/config.py`.
  - **Hermetic `pytest` isolation (`pyproject.toml` + `conftest.py`):** Registered strict
    `@pytest.mark.live_repo` (`--strict-markers`) and added an autouse `REPO_ROOT`/`cwd` sentinel
    isolation fixture in `conftest.py` with relative `TARSKI_BIN` normalization and dynamic module
    rebasing.
  - **Strict Miri warnings (`justfile` + `.github/ci.toml`):** Enforced `-D warnings` inside all
    three `check-miri` invocations.
  - **Parallel & Linux-CI diff-scoped mutation audits (`tools/tasks/mutants.py`,
    `.github/ci.toml`):** Added adaptive `-j min(8, max(1, cpu_count // 4)) --jobserver=true`
    parallelism (overridable via `--jobs` / `CARGO_MUTANTS_JOBS`) and `GITHUB_BASE_REF` fallback in
    `tools/tasks/mutants.py`, plus a Linux-only `pr_only = true` diff-scoped `check-mutants` CI job
    with `CARGO_MUTANTS_JOBS = "2"` triggered on `crates/**/*.rs` PRs (`cargo-mutants@27.1.0`
    exact-pinned via `taiki-e/install-action` in `.github/ci.toml`, keeping 4-OS `mise.lock` clean).
- [x] **Dictionary reorganization & morphological completeness (`tools/dictionaries/`):**
  - Audited all files under `tools/dictionaries/` and `.cspell.json`, separated project-domain
    terminology (`fractals-and-math.txt`) from shared systems/languages
    (`systems-and-languages.txt`) and tooling (`tooling-and-ci.txt`) vocabulary attached globally
    with `tarski` `cspell-dictionary-format`/`cspell-dictionary-parity` enforcement, consolidated
    complete morphological families (`rect`/`rects`, `blit`/`blits`/`blitted`/`blitting`,
    `ack`/`acked`), and pruned stale zero-hit entries.
- [x] **Historical synonym-dodge sweep, narrow identifier hygiene, & `[[contracts]]` numeric-bound
      migration:**
  - Activated single-tier `[naming]` AST, filename, and folder subword verification in `tarski.toml`
    (including `cvar`/`dur`/`fut`/`perm` families) and monotonic `[[naming.scoped]]` in
    `project.toml`, synced `docs/style/*.md` to prefer accurate domain morphology over synonym
    dodging, normalized `S0`/`S1`/`S2` identifiers (plus a focused `S1` clarity sweep renaming
    `MIN_ZOOM_FACTOR`/`MAX_ZOOM_FACTOR` -> `MIN_ZOOM_STEP`/`MAX_ZOOM_STEP` in `cartesian_space.rs` +
    `math_01`, `futex.rs` `condvar`/`duration`, `*_micros` units, and overlay/frame-slot locals),
    and mirrored `"crates/**/*_test/**/*.rs"` into root `.cargo/mutants.toml`.
  - Extended `tarski emit-contracts`, `manifest_freshness`, and `config-sorted` with repo-agnostic
    `manifest_constants` projection and `[[contracts]]` sorting (plus `build_wasm.py` `env.memory`
    page-limit verification), and migrated remaining duplicated numeric bounds (`PASS_COUNT`,
    `MIN_ITERATIONS`, `MIN_COLOR_STEPS`, `WASM_PAGE_BYTES`, `WASM_STACK_ALIGNMENT`,
    `WASM_INITIAL_MEMORY_BYTES`, `WASM_MAX_MEMORY_BYTES`, and `WASM_STACK_BYTES`) into
    `project.toml` `[[contracts]]` while keeping UI-only `MAX_WHEEL_ZOOM_FACTOR` local in
    `mouse_controller.ts`.

---

## Phase 4 — 120–240 Hz Gesture Reprojection, Rich Navigation, HUD/Status Bars, & Cost Stealing

Deliver rubber-band-free 120–240 Hz gesture reprojection, multi-touch/keyboard/rotation controls, a
Preset Gallery, scalable top/bottom HUD chrome, AA accessibility, and `u64` cost-aware work stealing
across desktop and web.

- [ ] **120–240 Hz `ack_seq`-anchored transient reprojection & rich canvas navigation:**
  - Wrap canvases in a permanent `<div id="viewport-stage">` owning all pointer/wheel/touch
    listeners (preserving scaled bitmaps across window resize instead of flashing black, and
    enabling seamless 2D <-> WebGPU `<canvas>` swapping in Phase 10).
  - Double-buffer committed frames in the Worker and apply only the **unacknowledged gesture
    residual** $T_{\text{current}} \circ T_{\text{ack}}^{-1}$ from the frame header's
    `(acknowledged_seq, pass_index, viewport_pose)`, compositing coarse `1/4096` blocks _under_
    sharp `1x` reprojection bitmaps during active drags to eliminate rubber-banding and
    resolution-shock flicker.
  - Add **integer-pixel pan compute reuse** (quantizing pan deltas to exact backing pixels while
    retaining sub-pixel pointer remainder in `PointerGestureController`): shift `SafeImage` pixels
    in-place (and Phase 5's `16 B/px` `1x` cache alongside it), translate and intersect a single
    `valid_rect` tracking already-completed viewport coverage, and dispatch **only the 1–2 newly
    exposed L-shaped edge strips** through `RenderCoordinator` before resuming higher AA passes on
    the preserved interior—keeping panning razor-sharp at `1x` even across throttled drags while
    leaving zoom to 120–240 Hz display reprojection and Phase 8 orbit/BLA reuse.
  - Replace `PointerGestureController.#flushPinch`'s sequential `CLIENT_PAN` + `CLIENT_ZOOM`
    dispatch with a single atomic similarity-transform wire command (`dx`, `dy`, anchor, `logScale`,
    rotation $\theta$) ahead of `ack_seq` residual reprojection and `valid_rect` pan-shift reuse,
    coalesce pointer/wheel/slider inputs per `rAF`, separate touchpad-pinch (`ctrlKey` wheel) vs.
    mouse-wheel sensitivity, and add two-finger pinch+pan+rotate, keyboard pan/zoom (`Arrows`,
    `+`/`-`, single-pointer non-drag alternatives, and `range` slider focus scoping), double-click
    zoom, `Shift+Drag` marquee zoom, an isolated-preview **Mandelbrot-to-Julia picker** (supporting
    tap/reticle selection on touchscreens plus string coordinate inputs), a curated **Preset
    Gallery** and `?` shortcut cheat-sheet, and **viewport rotation ($\theta$)**—keeping $\theta =
    0$ on the row-hoisted `cy` fast path and evaluating $\theta \neq 0$ from global pixel origins
    via CPU `(cos_theta, sin_theta)` and plain `*`/`+` for tile-split bit-exactness without software
    `libm::fma`.
- [ ] **Scalable top HUD bar, bottom status bar, `Ctrl+Z` Undo/Redo, & AA accessibility / mobile
      polish:**
  - Split chrome into a compact **top-left HUD action bar** (`Settings`, `Presets`, `Undo`/`Redo` on
    coalesced settle checkpoints—decoupled from browser `history.pushState`—`Reset`, `Julia Pick`,
    `Nucleus Find`, `Share`, `Save`, collapsing secondary actions into `"More"` on narrow screens)
    and a **bottom status bar** (phase-aware progress/ETA, shared non-modal toast feedback, and
    optional collapsible coordinate/magnification readout), respecting `100dvh` and
    `env(safe-area-inset-*)`.
  - Implement full WAI-ARIA `tablist`/`tab`/`tabpanel` roving `tabindex`, `aria-expanded` and
    `Escape` focus return, `<fieldset>` group labels, `aria-pressed` swatches, milestone-only
    `aria-live` announcements, `--z-*` stacking-context tokens (`isolation: isolate`),
    `prefers-reduced-motion` and photosensitive flash-rate caps on overlays/palette cycling,
    `prefers-reduced-transparency` and `forced-colors: active` opaque/bordered panel fallbacks,
    `>= 4.5:1` default panel contrast (`>= 75%` default opacity with a safe floor and adaptive
    borders), scroll-isolated `.tab-content` (removing `resize: both` inline style lock-in),
    `>= 24–44px` coarse-pointer hit targets, and a ~45%-height mobile peek-sheet that leaves the
    fractal visible while adjusting controls.
- [ ] **4K `fractal_server` streaming & `FramePresenter` hot-path optimization:** Profile 4K
      rendering/streaming end-to-end and land server `encode_frame_into` buffer reuse, `#blitTile`
      zero-subarray cleanup, and empirical `putImageData` / coarse-pass optimizations alongside
      Phase 4's double-buffered `FramePresenter` reprojection upgrade.
- [ ] **Deterministic headless browser E2E smoke suite (Tier-2 `just check-deep` + Linux CI):**
  - Add a deterministic headless browser E2E smoke test suite covering live canvas boot, Worker /
    Service Worker / cross-origin isolation handshake, interactive pan/zoom/settings transitions,
    and console/page-error assertions—wired into Tier-2 `just check-deep` and Linux CI on UI/Wasm
    PRs with zero `S1` runtime dependencies and zero mandatory agentic `browser` subagent gates.
- [ ] **Palette ergonomics, `1x` interior mask reuse, & `u64` summed-area cost-aware work
      stealing:**
  - Add gradient-bar stop selection/reordering and cyclic phase offset/animation, reuse `1x`
    interior masks to skip interior allocation/traversal on `4x`–`4096x`, and guide `Renderer` work
    stealing and ETA with a **`u64` summed-area table** (`128 x 64 = 64 KiB`, immune to `u32`
    overflow past `262k` iterations) tracking actual executed loop steps (excluding 0-step
    cardioid/bulb shortcuts) plus parent-to-child exponentially weighted moving-average rate
    inheritance.

---

## Phase 5 — `16 B/px` Quantized `1x` Cache, `FloatExp` Smooth/DE/3D Shading, `Oklab`, & 12-Bit LUTs

Enable instant 60–120 FPS client-side `1x` re-shading and global histogram mapping while eliminating
high-iteration float quantization, derivative overflow, `0/0` normal spikes, muddy gradient
midpoints, and 1-LSB LUT drift.

- [ ] **Memory-governed `16 B/px` `1x` cache, inter-pass CDF barrier, & Worker-local 60–120 FPS
      re-shading:**
  - Pack `(iter: u32, frac: u16, normal_angle: i16, log_de: f32, flags_basin: u32)` into
    **`16 B/px`** (`128` bits via tear-free SoA atomic planes / generation tags and
    `Vec::try_reserve` governed by Wasm memory headroom) so smooth coloring preserves fractional
    precision past `1,000,000+` iterations without blowing mobile heaps.
  - Enforce a `Renderer` barrier after `1x` when global histogram CDF is active (forcing `1x` if
    unchecked and excluding trapped interior pixels), rotate cached normals by $-\theta$, transfer
    `1x` shading planes to the Worker once `1x` completes so 2D circular light-pad, keyboard/numeric
    angle controls, and palette sliders re-shade locally at 60–120 FPS without `2 GB/s` WebSocket
    pixel floods, **skip directly to `4x`–`4096x` AA refinement** on drag release without
    recomputing `1/4096`..`1x` orbits, and fold `Overlay` toggles into `General`/`Render` so
    `Shading` fits cleanly as the 5th tab within `310px`.
- [ ] **Progressive pass sample reuse (top-left coarse alignment & 2D Sobol / R2 AA):**
  - Align coarse passes (`1/4096`..`1/4`) to top-left pixel centers (`origin + 0.5`) so coarse
    evaluations populate the `16 B/px` `1x` cache directly and `1x` skips already-evaluated
    coordinates (using stride-2 SIMD on even rows, cutting `1/4096`..`1x` compute by ~25%).
  - Replace redundant independent `4x`/`16x`/`64x` regular supersampling grids with a static-LUT
    progressive **2D low-discrepancy sequence (2D Sobol or Golden-Ratio R2)** backed by an on-demand
    memory-governed linear-RGB accumulator so every AA pass strictly appends new samples (~33% less
    AA compute, zero 8-bit rounding drift, zero regular-grid aliasing, and identical Phase 10 WebGPU
    lowering).
- [ ] **Mode-specialized smooth escape, `FloatExp` derivatives, `Oklab` gamut clamping, & 12-bit
      round-trip-exact LUTs:**
  - Keep plain integer kernels register-pure while raising smooth/3D `bailout_sq`
    ($\text{bailout\_sq}^d < \text{f64::MAX}$ with `!(norm_sq < bailout_sq)` `NaN`-safe exit),
    normalizing leading coefficients by **$d - 1$** ($\ln R + \frac{\ln |a_d|}{d - 1} > 0$),
    applying `rem_euclid` cyclic wrapping, and guarding two-step convergent smoothing against
    $\delta_{n-1} \ge 1$ pre-image-bulb `NaN` rings and $\delta_n == 0$ mantissa underflow.
  - Guard disconnected Julia $z'_n == 0$ (`0/0`) in DE and 3D normals, scale running derivatives via
    `FloatExp` so $|z'_n|^2$ never overflows at $10^{-12}..10^{-305}+$, clamp `Oklab -> linear sRGB`
    channels to `0.0..=1.0` before gamma encoding (matching CSS `linear-gradient(in oklab ...)` in
    `settings/color.ts`), and average sub-samples via half-bit rounded 12-bit (`4 KB` L1-resident)
    round-trip-exact `sRGB <-> linear` LUTs
    (`forall s: lin12_to_srgb8[srgb8_to_lin12[s]] == s`)—syncing `ui-architecture-and-ux/SKILL.md`
    and `.agents/review_overlay.md` with `#viewport-stage`, top HUD / bottom status chrome, the
    5-tab `Shading` layout, and Worker-local `1x` re-shading.

---

## Phase 5b — `tarski_core` Single-Parse `FileFacts` IR, Fused Rules, & Parallel Execution

Pure-`S0` maintenance interlude ahead of Phases 6–10's multi-crate Rust expansion (`schema.rs`,
expanded kernels, `fractal_math`, `fractal_formula`, `fractal_gpu`), reclaiming `tarski_core/src/`
directory-stem headroom and eliminating cross-domain AST re-parsing across CLI and LSP.

- [ ] **Single-parse `FileFacts` IR, fused `Rule` dispatcher, & parallel `RepoVfs` execution
      (`tools/tarski/`):**
  - **Single-parse `FileFacts` IR:** Parse each file strictly once with its native compiler-grade
    parser (`syn`, `oxc`, `ruff`, custom CSS/HTML) and project a compact `FileFacts` summary
    (`imports`, `declarations`/visibility/call-graph, `comments`) feeding cross-language rules
    (`no-ambiguous-bool-params`, `no-nested-named-fns`, `*-import-band`, `*-public-first`,
    `*-call-stepdown`, import cycles, `rust-test-only-pub`/`dep`, `no-suppression`), `topology/`,
    and `proof_symbols` with zero re-parsing (`2–4x` parse elimination).
  - **Fused single-pass `NodeKind` `Rule` dispatcher (`O(1)` per-node dispatch):** Replace separate
    full-file `Visit` passes (`6` in Rust, `8` in TypeScript) with one cache-hot DFS walker per
    language maintaining shared `ScopeState` (`in_test_scope`, `in_extern_no_panic`,
    `fn_body_depth`) and dispatching pluggable `Rule` implementations via a startup-built `NodeKind`
    bitmask/table (`O(M + matched_nodes)` instead of `O(R * M)`).
  - **Zero-dep `std::thread::scope` parallelism & incremental LSP `FileFacts` cache:** Fan out
    per-file parsing, fused rules, and `FileFacts` extraction across CPU cores over immutable
    `Arc<[u8]>` `RepoVfs` snapshots (sorting diagnostics deterministically), and cache per-file
    `Arc<FileFacts>` in `tarski_lsp`'s `WorkspaceSession` so cross-file checks (`css-var-parity`,
    `proof-symbol-parity`, import graphs, `rust-test-only-pub`) update incrementally on single-file
    edits.

---

## Phase 6 — Crash-Safe Persistence, On-Demand Share Links, & Streamed RGB Save-Only Mode

Persist sessions and user creations safely, share lossless PNGs and exact GitHub Pages links across
platforms, and stream multi-gigapixel exports without RAM blowups or premature server shutdowns.

- [ ] **Crash-safe persistence, `fractal_state::schema`, & isolated user files:**
  - Add `crates/fractal_state/src/schema.rs` (`pub mod schema`, `SCHEMA_VERSION`, `StateSnapshot`
    covering viewport pose + render/palette state, `encode_state_json`, `decode_state_json`) and
    persist versioned (`schemaVersion`) JSON state with string/hex-ready coordinate fields, storing
    volatile `session.json` separately from user `bookmarks.json` and `palettes.json` in OS user
    directories (`%APPDATA%`, `$XDG_CONFIG_HOME` / `$XDG_DATA_HOME`,
    `~/Library/Application Support`) via debounced temp-write + `sync_all` + Windows-AV-retry
    `rename`, a **startup-only** dirty-boot sentinel (armed only across boot restore and initial
    coarse pass so `Ctrl+C` never wipes sessions), `--reset-session`, and namespaced
    `IndexedDB`/`localStorage` (`fractal-explorer:v1:*`, also boot-sentinel guarded) plus JSON
    export/import on web (`#...` URL hash takes precedence on fresh tab open).
- [ ] **Chunk-filtered PNG metadata, on-demand `#...` share URLs, & inflation/resource bounds:**
  - Walk PNG `(len, type)` chunk headers on the client to extract **only** the `<= 64 KiB` fractal
    metadata chunk (skipping multi-MB `iCCP`/`eXIf` pre-image-data chunks), generate canonical
    GitHub Pages `#...` share links **on demand** in a `Share` dialog using compact **hex/base64url
    binary mantissa + exponent** (`O(L)` exact `0-ULP` round-trip without `history.replaceState`
    rate-limit errors, prompting embedded-PNG sharing above ~`2 KB`), enforce strict
    post-decompression (`<= 64 KiB`), string-length, exponent, and degree bounds in `fractal_state`
    (backed by hostile-input fuzz corpora in `just check-deep`), and register a
    `security-untrusted-boundaries` specialist in `project.toml` `[[review.specialists]]` once
    hostile PNG, URL, and file-export parsers land.
- [ ] **Direct-to-disk server PNG exports & decoupled Save-Only Mode:**
  - Keep `fractal_engine` producing pure raw RGB pixel strips (`3 B/px`), using the small
    `#![forbid(unsafe_code)]` pure-Rust `png` crate in native host crates (`fractal_server` and
    Phase 10 CLI `fractal_gpu`, verified by exact Rust PNG round-trip decode tests in `just check`)
    and native browser `CompressionStream("deflate")` / `OffscreenCanvas.convertToBlob` on
    `fractal_wasm`.
  - On `fractal_server`, stream Save-Only exports **directly to disk** inside a dedicated export
    directory (`--output-dir` CLI override, accepting only sanitized `[A-Za-z0-9_-]` filename stems
    over WebSocket via `.png.part` + `sync_all` + atomic rename and incrementing the server's
    active-job idle-exit refcount so exports finish cleanly even if the browser closes, streaming
    lightweight progress + downsampled preview strips while connected); on `fractal_wasm`, open
    `showSaveFilePicker` synchronously inside the click gesture on Chromium with RAM-capped `Blob`
    fallback warnings on Safari/Firefox.
  - Run a fast `1x` histogram pre-pass (or reuse viewport CDF) when Global Histogram CDF is active,
    evaluate each `>= 256`-row strip's bottom seam row independently for
    `FloodFill`/`MarianiSilver`, and drive web export progress via Worker timers (acquiring optional
    foreground screen wake lock on Main Thread only while visible).

---

## Phase 7 — Expanded Built-In Fractals, `FloatExp` $2\times 2$ Real Jacobians, & Smith Division

Expand register-resident native kernels across non-holomorphic folding and convergent root-finding
families ahead of deep-zoom perturbation and the general formula compiler.

- [ ] **Escape-time & non-holomorphic folding kernels:** Add **Burning Ship** (using the upright
      conjugated recurrence `(|Re(z)| - i|Im(z)|)^2 + c` so it renders mast-up with bow on the left
      at $\theta = 0$ under upward `+Im(c)`, while Phase 9 supports either sign), **Tricorn /
      Mandelbar**, **Celtic**, and integer-power **Multibrot**—forcing `Scanline`
      (`effectiveStrategy`) across **Burning Ship, Tricorn, Celtic, and Newton** alike, and
      propagating a **shared-exponent `FloatExpJacobian` (`[f64; 4] + i32`)** for $2\times 2$ real
      cotangent pullback $J_n^T z_n / |z_n|^2$ with rank-1 fold-pre-image zero-norm ($\|J_n^T
      z_n\| == 0$) guards so non-holomorphic DE and 3D normals never overflow past `10^-150` or
      produce `0/0 = NaN` spikes.
- [ ] **Overflow/zero-safe convergent Newton kernels:** Add built-in **Newton fractals** (`z^3 - 1`,
      `z^4 - 1`, canonical polynomials) using Smith scaled complex division with immediate
      zero-denominator/`NaN` bailout (guarding critical points such as $z_0 = 0$) and pre-image-safe
      two-step smooth plus deterministic canonical root-basin shading—updating `AGENTS.md` to permit
      guarded division in rational kernels.

---

## Phase 8 — `fractal_math`, Pinned-Window BLA, Dual-Orbit Julia Rebasing, & Deep Zoom

Extract a dedicated zero-dependency `fractal_math` crate and break past the `f64` precision floor
(~`10^-15`) using Bilinear Approximation (BLA), critical-point dynamic rebasing, and memory-bounded
checkpoint orbit windows.

- [ ] **Dedicated `fractal_math` crate (`[profile.dev.package.fractal_math] opt-level = 2`):**
      Pure-Rust limb-array `BigFloat` (truncated schoolbook + Karatsuba with `deg_c`-scaled and
      `>= 2` truncation guard limbs, **50-line fixed-guard-digit decimal conversion** for text
      inputs, and exact hex/base64url mantissa serialization, covering past `10^-3,000`) plus
      `FloatExp` / `FloatExpComplex` (upgrading `CartesianSpace::scale_inv` and `Julia.c` past
      $10^{-324}$ while keeping `just check` `< 2.0 s`).
- [ ] **Pinned Window `0` + checkpoint `ReferenceOrbit`s, close-approach side-table, & nucleus
      finding:**
  - Store `262,144`-step `(f64, f64)` orbit windows (`4 MiB`) **paired with a sparse
    `Vec<(u32, FloatExpComplex)>` side-table** for close approaches ($|X_n| < 10^{-300}$ or $|Y_n| <
    10^{-300}$ so $Z_n$ never flushes to `0.0` at `10^-500+`).
  - **Permanently pin Window `0` and its local BLA skip tree (`~14 MiB`)** alongside `BigFloat`
    orbit checkpoints every `262,144` iterations (`~200 KiB`) and multi-wavefront worker sample
    buckets (`4,096–16,384` samples/worker), reuse valid orbits across `Pan`/`Zoom`/`Rotate`, poll
    `interrupt_flag` every ~`4,096` steps in **both** `ReferenceOrbit` and per-pixel perturbation
    loops (`< 16 ms` cancellation), and support holomorphic Newton-Raphson plus backtracking
    line-search $2\times 2$ real-Jacobian nucleus finding (crease-safe on real-axis $c_y = 0$
    Burning Ships).
- [ ] **Direct Bilinear Approximation (BLA) & Mandelbrot / Dual-Orbit Julia / Burning Ship
      rebasing:**
  - Build **BLA** ($O(M)$ linear skip tables valid at $n = 0$ and after every rebase, rebuilding
    merged validity radii when $|\Delta c|_{\max}$ grows on zoom-out/pan, and clamping Burning Ship
    1-step BLA radii to axis clearance $\min(2\varepsilon |Z_n|, |X_n|, |Y_n|)$).
  - Use **single-reference critical-point dynamic rebasing** ($|Z_m + \delta| < |\delta| \implies m
    \leftarrow 0$) on Mandelbrot and component-wise axis-fold checks on Burning Ship, **precompute a
    second Critical-Point Reference Orbit on Julia sets** ($Z^{\text{crit}}_0 = 0$, since
    $Z^{\text{view}}_0 = z_{\text{center}} \neq 0$), reserve secondary Pauldelbrot glitch orbits
    strictly for unresolved/multi-critical cases (forcing `Scanline` whenever multi-reference passes
    run), enforce bidirectional `FloatExp <-> f64` promotion/demotion around `10^-140` without
    per-pixel delta `CycleDetector` false positives, and verify with pre-periodic and sub-`10^-308`
    close-approach `BigFloat` oracles in `just check` (sparse probes) and `just check-deep`
    (`128x128` grids)—capturing deep-zoom/BLA/rebasing invariants in a dedicated progressive
    `.agents/skills/deep-zoom-perturbation/SKILL.md` skill (registered under
    `[project].portable_exempt_paths` in `project.toml`) and `.agents/review_overlay.md` so
    `AGENTS.md` stays `< 15,000` bytes.

---

## Phase 9 — `fractal_formula`, $O(M)$ Forward-Mode AD, Soundness Analysis, & CPU Bytecode VM

Add a dedicated `fractal_formula` crate compiling user equations via $O(M)$ Forward-Mode Automatic
Differentiation to a register/SIMD CPU Bytecode VM (keeping 100% of GPU shader emission deferred to
Phase 10), paired with a wide Formula Drawer.

- [ ] **Depth- & degree-bounded Pratt parser + $O(M)$ Forward-Mode AD over CSE/SSA DAG IR:**
  - Parse formulas with strict AST recursion, node, **and propagated total polynomial degree
    (`<= 32`) caps** (blocking composed `((((z^8)^8)^8)^8)` degree blowups), lowering Forward-Mode
    Dual, holomorphic 3-Jet, or **$2\times 2$ real-Jacobian matrix Newton** (when
    `conj`/`re`/`im`/`abs` appear, guarding `abs(0)` `0/0`) over a CSE/SSA DAG IR in strictly $O(M)$
    ops.
  - Pair with canonically quantized/sorted deterministic root-basin coloring, `.to_bits()`
    signed-zero cycle checks across branch cuts, and typing-debounced diagnostics plus capability
    badges (`effectiveStrategy`, `perturbationSupported`) inside a **collapsible Formula Editor
    drawer (`min(520px, 100vw - 20px)`)**.
- [ ] **Polynomial interior-skipping preconditions & multi-critical perturbation:**
  - Enable `FloodFill`/`MarianiSilver` only when static analysis proves: (1) $F(z, c)$ lowers to a
    bivariate polynomial with `deg_z >= 2`, bounded `deg_c`, and dynamic escape radius
    $R > |a_d|^{-1/(d-1)}$, (2) $z_0$ and $c$ are holomorphic polynomials in the **same** complex
    screen variable $\zeta$, (3) `NaN`-safe `!(norm_sq < bailout_sq)` infinity bailout, and (4)
    uniform interior shading under single-pass evaluation; otherwise fall back to `Scanline`.
  - Lower degree-bounded binomial delta recurrences, BLA, and simultaneous root-found critical-point
    ($\partial F / \partial z = 0$) secondary reference orbits for polynomial ASTs.
- [ ] **CPU Register/SIMD Bytecode VM:**
  - Emit a `Copy`, zero-allocation register/super-instruction and lane-compacted SIMD `BytecodeVM`
    (sharing identical binary-power lowering and hardware-FMA gating between `eval_ast` and
    `BytecodeVM` for `0-ULP` scalar parity, with `4,096`-step interrupt polling and narrow
    `#[expect(clippy::cognitive_complexity)]` strictly on the hot dispatch loop)—documenting parser,
    AD, soundness, and VM parity rules in `.agents/skills/formula-and-gpu/SKILL.md` (registered
    under `[project].portable_exempt_paths` in `project.toml`) and `.agents/review_overlay.md`.

---

## Phase 10 — Co-Located Browser WebGPU, `fractal_formula` Shader Code Generation, & Opt-In `fractal_gpu`

Consolidate 100% of GPU work at the end—accelerating built-in fractals, deep-zoom perturbation, `1x`
re-shading, and `fractal_formula` SSA DAGs via browser WebGPU without WebSocket VRAM round-trips,
`128 MiB` overflows, or TDR driver resets.

- [ ] **Co-located uniform browser WebGPU, native desktop `BigFloat` orbit assist, & safe canvas
      switching:**
  - Run interactive GPU pixel rendering **100% uniformly in browser WebGPU** across both `src/web/`
    and `src/server/` (eliminating `48`-bit `df64` vs. `53`-bit `f64` seams and PCIe/WebSocket
    read-backs; on `src/server/`, `fractal_server` computes fast native 64-bit `BigFloat`
    `ReferenceOrbit` and BLA windows and streams those compact `~4 MiB` tables to browser WebGPU),
    while placing opt-in native `wgpu` in `[workspace] exclude` `fractal_gpu` strictly for headless
    CLI, multi-gigapixel exports, and `just check-deep` shader parity CI tests.
  - Present via a persistent 8-bit RGBA `GPUTexture` and UV-reprojection blit shader (sharing Phase
    4's `ack_seq` `3x3` affine matrix for 120–240 Hz gestures and 32-bit integer **2D storage
    textures** for 120 FPS `1x` re-shading, exempt from `128 MiB` storage-buffer caps), swapping
    dedicated 2D / WebGPU `<canvas>` elements inside `<div id="viewport-stage">` for seamless GPU
    toggling and `device.lost` CPU fallback.
- [ ] **Spatial `512x512` + `< 16 ms` TDR-paced slicing, uniform-XOR Veltkamp `df64`, `FloatExp32`
      deltas, & shader emitter:**
  - Outer-slice **spatially (`<= 512 x 512` x `1..4` sub-samples = `16–64 MiB` constant VRAM,
    strictly `< 128 MiB` `maxStorageBufferBindingSize` even at 8K)** and inner-slice `< 16 ms`
    bounded `for (var i: u32 = 0u; ...)` iteration windows paced to `<= 2` in-flight submissions via
    `queue.onSubmittedWorkDone()`, validating `(render_id, generation)`.
  - Implement WebGPU `df64` via Veltkamp bit-cast splitting with **runtime uniform-zero XOR
    barriers** (so Tint/Naga/DXC `InstCombine` cannot fold splits back to `f32`), promote
    **perturbation deltas $\delta_n$, small $Z_n$, BLA coefficients, and derivatives** to
    `FloatExp32` / `FloatExpDf64` past `~10^-30` (overcoming `f32`'s `10^-38` exponent floor), and
    add the **`SSA DAG` WebGPU compute-shader emitter** (`let t_k = ...;` bindings, sanitized
    `t0..tN` identifiers) to `fractal_formula`—validating all static and emitted shaders on CPU
    inside `fractal_gpu` (`just check-deep`, zero extra crates in the default `Cargo.lock`) via
    `naga`'s front-end parser and validator (no GPU required, plus recommending the WebGPU shader
    language-server extension in `.vscode/extensions.json`) and extending
    `.agents/skills/formula-and-gpu/SKILL.md`, `project.toml` (`[[review.specialists]]`
    `fractal_gpu/` and shader routing), and `.agents/review_overlay.md` with `< 128 MiB` slicing,
    TDR pacing, and `df64` barrier invariants.
