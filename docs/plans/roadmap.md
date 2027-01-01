# Roadmap

Planned engineering upgrades and product milestones for `fractal-explorer`, ordered in **recommended
implementation sequence** so each phase establishes the foundation needed by downstream work with
minimal rework. Each active `Phase N` corresponds to the `0.N.x` release series (bumping
`[workspace.package].version` in `Cargo.toml` to `"0.N.0"` on the first PR of `Phase N`, with CI
stamping `v0.N.0`, `v0.N.1`, … sequentially). Every phase upholds the repository's core principles:
mechanical sympathy on hot paths, zero unnecessary dependencies, strict unidirectional layering, and
always-on deterministic verification. Unscheduled feature ideas, exploratory roadmaps, and workflow
concepts live in [`backlog.md`](backlog.md).

**Documentation lifecycle:** Git commits and PR descriptions own historical "what/why";
`docs/style/`, `.agents/skills/`, and `.agents/review_overlay.md` own living invariants;
`roadmap.md` owns upcoming work, downstream divergence notes, a transient
`## Next S0 / S2 Maintenance PR` H2 above the active `## Phase N` (strictly omitted when empty,
populated by Bucket-3 `S0`/`S2` compounding items), and 2-stage pruned completions (each completed
sub-PR collapses to `1` `[x]` line with deferrals relocated to their target phase; each completed
integer `Phase N` merges all sub-phases into `1` `[x]` line under `## Completed Phases`);
[`backlog.md`](backlog.md) deletes items on promote, ship, or obsolescence.

---

## Completed Phases

- [x] **Phase 1 — Live Bug Fixes, Build Hygiene, Localhost Security, & Automated Releases**
- [x] **Phase 2 — Multilayer Cargo Workspace, Hardware SIMD/FMA Dispatch, Two-Tier Tests, `tarski`
      `S0` Verifiers/LSP, Composite `tsc -b` UI Split, & `AppStateSnapshot` Reconciliation**
- [x] **Phase 3 — `fractal_wasm` GitHub Pages PWA, `64x64` Dirty-Tile + `rAF` Streaming, Uncapped
      Overlay Telemetry / `CloseFrame(4000)` Reconnect, `S0` Identifier Hygiene, & `[[contracts]]`
      Constant Migration**

---

## Next S0 / S2 Maintenance PR

- [ ] **Declarative `[prebuilt_tools.<id>]` in `tools/ci` (triggered on `N >= 2` workspace-built
      `S0` binaries or external `tools/ci` adoption before standalone `tarski` extraction):**
      Replace the 4 hardcoded `"tarski"` hooks in `tools/ci/schema.py` (`SUPPORTED_PREBUILT_TOOLS`)
      and `tools/ci/generator.py` (`SETUP_TARSKI_ACTION`, `TARSKI_BIN`, `produces_tool == "tarski"`)
      with a declarative `[prebuilt_tools.<id>]` table in `.github/ci.toml` (`setup_action`,
      `env_var`, `bin_path`, `bin_path_windows`). Omit/delete this item if `tarski` extracts to
      standalone `mise`-installed releases first.

- [ ] **Run Rust example test modules automatically in `just check` and CI:** Pass `--all-targets`
      to `cargo nextest run --locked --workspace` in `.github/ci.toml` and `justfile` (and run
      `just fix-ci`) so any future `examples/` test module runs automatically without requiring
      manual `[[example]] test = true` opt-ins.

- [ ] **Expand `tarski` `html-tab-target-parity` to validate static WAI-ARIA `role="tab"` /
      `role="tabpanel"` ID references:** Now that `index.html` drives tab switching directly from
      `aria-controls` without duplicate `data-tab-target` attributes, extend
      `tools/tarski/crates/tarski_core/src/lang/html/rules.rs` to verify `aria-controls` on
      `role="tab"` and `aria-labelledby` on `role="tabpanel"` reference existing `id` attributes in
      the same HTML document (without flagging dynamically mounted dialog/panel triggers).

- [ ] **Expand `proptest` property suites across `tools/tarski/` parsers and codecs:** Extend
      `tools/tarski/`'s `[dev-dependencies]` `proptest` coverage beyond
      `tools/tarski/crates/tarski_core/src/vfs/gitignore.rs` to the remaining hand-written parsers
      and byte/UTF-16 codecs (`tools/tarski/crates/tarski_core/src/lang/css/parser.rs`,
      `tools/tarski/crates/tarski_core/src/lang/html/parser.rs`,
      `tools/tarski/crates/tarski_core/src/rules/text_fix.rs`,
      `tools/tarski/crates/tarski_lsp/src/session.rs` UTF-8 <-> UTF-16 & `apply_content_change`, and
      `tools/tarski/crates/tarski_lsp/src/transport.rs`), keeping every suite bounded under
      `prop-case-bound` and `test-prop-tail-band`.

- [ ] **Enforce Oxlint `no-restricted-globals` (`document`, `window`) on pure `core_dom/` helpers:**
      Extend the worker `eslint/no-restricted-globals` override in `.oxlintrc.json` to pure DOM-free
      `core_dom/` helpers (`*_format.ts`, `*_math.ts`, `shortcut_registry.ts`, `touch_gesture.ts`)
      so bare `document`/`window` reads fail statically across untested branches as well as pure
      Node tests.

- [ ] **Enforce `*_test.rs` suffix on Rust `tests/it/` submodules:** Narrow `is_rust_it_test_file`
      in `tools/tarski/crates/tarski_core/src/topology/test_layout.rs` so only Cargo's required
      `tests/it/main.rs` entrypoint is exempt (requiring `*_test.rs` or `testing/` for all sibling
      `tests/it/` submodules) and rename `crates/fractal_engine/tests/it/deep_oracles.rs` to
      `deep_oracles_test.rs`.

---

## Phase 4 — Rotational Camera, Rich Navigation, HUD/Status Bars, & Cost Stealing

Deliver rotational camera control (`ViewportPose` / `TransformView` / `SetView`), zero-black
deferred resize, multi-touch/marquee/keyboard navigation, a Preset Gallery, scalable top/bottom HUD
chrome, AA accessibility, and `u64` cost-aware work stealing across desktop and web.

- [x] **Rotational camera, zero-black deferred resize, & rich canvas navigation (`4a`):**
      `ViewportPose`/`RotatedRow`, grouped optional `TransformView`/`SetView`, direct single-surface
      deferred zero-black resize, and `#viewport-stage` pinch/wheel/marquee/`Ctrl+Drag`/keyboard
      controls.
- [x] **HUD coordinator, `?` shortcuts modal, inline RGB Mandelbrot $c$-map, & Curated Preset
      Gallery (`4b`):** Modular `core_dom/styles/`, unified `mountExplorerUi`,
      `HudSurfaceCoordinator` (`--z-hud`), `?` shortcuts modal, `Fractal::default_view` +
      `ExplorerCommands` (`applyPreset`), raised `10M` max-iterations cap with `1k..10M` log slider,
      pure `const` Rust preset catalog (`fractal_state::presets`, 24 geometric landmarks—12
      shallow-to-deep Mandelbrot + 12 paired Julia including Siegel and parabolic implosion
      dust—with compile-time `const` invariants and 4K `CartesianSpace::from_view` parity tests on
      `ServerInit.presets`), shared `16x` RGB PNG asset generator (`examples/generate_assets/`)
      rendering RGB `mandelbrot_map.png` + 24 preset thumbnails, inline rAF-coalesced 2D Mandelbrot
      pad with decimal `cx`/`cy` inputs, uniform inline `<svg>` top-left HUD icons, and Preset
      Gallery (`P` shortcut, family filter pills, desktop stay-open / mobile `<= 640px` auto-close
      with scroll-position restoration, and bidirectional Rust-to-bundle PNG parity).
- [x] **AA accessibility, contrast floor, scroll-isolated settings, & `~45dvh` mobile peek-sheet
      (`4c-1`):** `80%` AA default panel opacity (`50–100%` safe floor, normalized at the DOM slider
      boundary and asserted in `AppStateStore`) with theme-reactive adaptive
      `--color-border`/`--color-active-bg` tokens, `aria-controls`-driven WAI-ARIA
      `tablist`/`tab`/`tabpanel` roving `tabindex` and `ArrowLeft`/`ArrowRight`/`Home`/`End`
      navigation (`settings/tabs_dom.ts`, keeping `Fractal` in the 5-tab `Settings` drawer), native
      `<fieldset>`/`<legend>` `Sampling:` group, `aria-pressed` palette swatches, consolidated
      `FRACTAL_FAMILY_LABELS`, scroll-isolated `.tab-content` (removing `resize: both` lock-in,
      horizontally scrollable `.tabs-header`) with panel-owned `onBeforeClose`/`onAfterOpen` scroll
      hooks on `HudSurfaceCoordinator`, `>= 24–44px` coarse-pointer targets, and a `~45dvh` mobile
      bottom peek-sheet on `<= 640px` viewports (keeping `#presets-panel` open on mobile preset taps
      and offsetting `.status-pill` via `body.hud-panel-open`).
- [x] **Auto-hiding progress bar, opt-in Diagnostics panel, glass theme controls, & Overlay tab
      reorganization (`4c-2`):** Control-plane 12-pass sample-coverage tracking (`[u8; PASS_COUNT]`
      packed into 3 `u32` words) across 23-word (92-byte) binary frames and 28-word
      `SharedFrameSlot` headers (shared `encode_frame_header_words`, single-pass tear-free
      `FrameCursor::poll` hoisted behind the coarse-pass gate, zero hot-path atomics), shared
      `decodeFrameHeader` across `frame_decoder.ts` and `wasm_frame_slot.ts`, unified `PASS_SPECS`
      verified against Rust `PASSES`, shared `WorkerRenderStatusTracker` + 4-line
      `isWorkerRenderStatus` emitting state-change-throttled `WorkerRenderStatus` (`tag 4`,
      replacing `WORKER_RENDER_ACTIVITY` across `fractal_server` and `fractal_wasm` with orthogonal
      `RenderProgressState` (`"empty"` / `"restarting"` / `"progress"`) + optional
      `ViewportTelemetry` so live drags stream continuously and zero frame buffers stay pinned),
      pure `core_dom/hud/render_status_format.ts` formatting, intermediary `core_dom/hud_shell.ts`
      (`createExplorerHudShell` owning boot-to-ready `StatusBarDom`, `WakeLockController`, and
      single-pass status fan-out while wrapping stateless `mountExplorerUi`), pre-`ServerInit`
      bottom-center `core_dom/hud/status_bar_dom.ts` composing sibling `status_alerts_dom.ts`
      (deleting `status_pill_dom.ts` and dropping Undo/Redo in favor of Presets and Phase 6
      Bookmarks/Share links) with a `pointer-events: none` `360×24 px` steep-exponential
      (`5% -> 100%`) translucent red-to-green glass telescoping progress bar that shows immediately
      on render start, holds settled emerald for `0.6 s` before fading out (staying visible while
      `Paused`, lifting as a slim `18px` strip above `4c-1`'s `~45dvh` mobile peek-sheet), stacks
      clickable notices and toasts above it, and announces `Ready at <pass>` once via one
      milestone-only ARIA live region; an opt-in title-free Diagnostics panel
      (`core_dom/hud/diagnostics_panel_dom.ts`, `D` shortcut and Activity icon trigger in
      `#canvas-controls`, registered with `HudSurfaceCoordinator`, lazy-flushed on open with
      dirty-checked viewport/pass updates and scroll restoration) displaying **Viewport** (`Center`
      as complex `a ± bi`, superscript scientific `Scale`, `Angle`, and `Resolution`) and **Render**
      (live status summary plus a compact 3-column per-pass progress grid); plus title-free Presets
      (`aria-label="Presets"` matching `#settings-pane`), two-section `Fractal` (`Fractal` +
      `Parameters` with centered `Mandelbrot c-map` title), symmetric desktop panel gutters
      (removing `scrollbar-gutter: stable` and reclaiming full desktop panel height),
      `General -> Panel Theme` sliders (`Opacity 0–100%` default `50%`, `Blur 0–16 px` default
      `4 px`, adaptive `Text Shadow 0–100%` default `80%`, `Border 0–100%` default `20%`,
      translucent `--color-active-bg`), and `Overlay` tab reorganization (`Live Workers` ->
      `Motion & Events` -> `Style` with `By Thread` default and descriptive labels).
- [x] **Two-tier `1/4096..1x` & `4x..4096x` scheduling, `FrameWakeLatch`, per-tile `tile_step`
      subsampling, & direct `FramePresenter` (`4d-1`):** Replaced active poll timers with an
      edge-triggered `SeqCst` Dekker `FrameWakeLatch` across `fractal_server` and `fractal_wasm`;
      added pure 2D horizontal+vertical same-step `DirtyRectMerger`, per-`64x64`-tile `AtomicU8`
      `tile_steps` (`<= 7` monotonic `fetch_min` updates per tile across power-of-two `1..=64`, zero
      per-pixel atomics), zero-clear `reset_tile_metadata()` when `1/4096` overwrites every tile
      (falling back to `SafeImage::clear()` otherwise) paired with `mark_written_dirty()` reconnect
      safety; split scheduling into a barrier-free `1/4096..1x` base stage and a `4x..4096x` AA
      stage on a single `SafeImage` with `64 px`-aligned coarse partitions/splits, single-byte
      `TaskControl` deferred `SplitWhenFine -> INTERRUPT_SPLIT` handoff on entering `step == 1`,
      unified Tier-1/Tier-2 split overlays, final-stage-only completions, and 2-stage cooperative
      `YieldBudget` slices; packed the 3-bit geometric `log2(step)` code (`0..=6`, code `7`
      reserved) into tile header word 2 (`TILE_STEP_SHIFT = 29`, `TILE_WIDTH_MASK`) with zero
      wire/ABI growth and streaming `append_rect_strided_le_bytes`; deleted `FramePresenter`'s
      full-res CPU `#imageData` shadow buffer in favor of unified direct `<= 960 KiB` strip and
      lazily allocated `<= 480 KiB` coarse scratch blits (`0.0 px` edge alignment, zero-staging
      deferred zero-black resizes); and coalesced WebSocket `WORKER_RENDER_STATUS` updates onto
      `rAF` in `FractalClientSession`.
- [x] **Add `1/1024` (`step = 32`) progressive pass (`4d-1b`):** Inserted `step = 32` (`1/1024`)
      into `PASSES` (`PASS_COUNT = 13`, `BASE_STAGE_PASS_COUNT = 7`, `DEFAULT_PASS_COUNT = 10`,
      reusing `log2(32) = 5` in the 3-bit tile header with zero `fractal_core` changes), bumped
      `PASS_PROGRESS_WORDS` (`3 -> 4` with compile-time Rust zero-padding proof and fail-fast TS
      zero-padding validation), `FRAME_HEADER_WORDS` (`23 -> 24`, 96 bytes), and
      `FRAME_SLOT_HEADER_WORDS` (`28 -> 29`), prepended the 13th cool ramp stop in
      `overlay/palette.ts`, laid out `Settings -> Render` Sampling checkboxes as a Sampling-scoped
      3-column `6–1–6` grid with centered `1x`, and synced `PASS_SPECS`, golden binary frames
      (`step = 32` tile and pass-12 word-3 cases), and Rust/TS/E2E tests ahead of `4d-2`.
- [x] **Lossless backend pan-shift, bounded `render_id` preemption, & `0 ms` live dark-matte
      compositor (`4d-2`):** Added in-place/copy `SafeImage` integer pan-shifting with zeroed
      exposed margins, cleared dirty-tile bits, straddling `tile_steps == 1` protection,
      `ValidRects` nested per-pass region tracking clamped to published passes
      (`restore_to_published` + `FrameState::rollback_last_publish` on unread `SharedFrameSlot`
      cancellation) and `decompose_exposed_regions` disjoint `64`-aligned bulk + fringe scheduling,
      `(surface_epoch, pan_x, pan_y)` in the 27-word (108-byte) binary frame header and 32-word
      `SharedFrameSlot`, `FrameState::is_in_coarse_first_pass` holding strictly the render's initial
      coarse pass (`passes.first_pass()`), bounded `1`-slot `render_id` preemption in `FrameAckGate`
      (`<= 2` in-flight frames strictly on `render_id` change) paired with bounded `<= 2` pre-epoch
      holding and `"arm-if-idle"` gesture barriers in `FractalClientSession`, `CartesianSpace`
      `[[contracts]]` bounds + `cartesian-space.golden.json` Rust-to-TS parity, and
      `coordinator/{command,scheduler}.rs` decomposition; paired with a thin 2-surface `0 ms` live
      dark-matte `FramePresenter` (`imageSmoothingEnabled = false`, zero pose-hold FPS cap, zero
      `64x` pan erosion), leading-edge spatial dispatch from idle + pure-pan `CLIENT_TRANSFORM_VIEW`
      `WorkerCommandGate`, shared `PresentationPipeline`, zero-`rAF`-hop integer backing-pixel
      pointer/keyboard pans (`MessageChannel`-coalesced two-finger pinch), and deterministic
      Playwright headless Chromium E2E checks across pan, zoom, and rotate.
- [ ] **Zoom/rotate progressive continuity & coarse-pass optimization (`4d-3`):** Revisit zooming
      and rotating responsiveness and coarse-pass skipping (applying lessons from `4d-2`'s pan
      pipeline without stalling `pass 0` or introducing partial-frame drop-outs).
- [x] **Deterministic headless browser E2E smoke suite (`4e`):** Added a Tier-2 `playwright-core`
      (root `devDependencies` only, zero `S1` deps) + `node --test` headless browser smoke suite
      under `fractal-explorer-ui/tests/e2e_browser/` (`ui-e2e` `S2` target, isolated
      `target/e2e-web-dist`, zero `sleep()`/`waitForTimeout()`) covering strict-CSP `fractal_server`
      `OffscreenCanvas`/WebSocket streaming, COI Service Worker COOP/COEP `SharedArrayBuffer`
      threaded Wasm and blocked-SW single-threaded fallback, compositor `page.screenshot`
      `createImageBitmap` RGBA pixel variance/diffs, PNG thumbnail/map loading, desktop `1280×720`
      and mobile `375×667` peek-sheet/`.status-bar` lift/a11y focus restoration and
      keyboard-scrollable `.diagnostics-body`, pan/wheel/marquee/`R`/`P`/`D`/`?` shortcuts, live
      Diagnostics readouts, Mandelbrot↔Julia switching, and two-tab `CloseFrame(4000)` preemption +
      Reconnect—wired into standalone `just check-deep-browser`, incremental `just check-deep` (via
      repo-agnostic `job_deps = ["check-deep-wasm"]` reusing `release-symbols` Wasm), and an
      `ubuntu`-only `deep-browser` CI lane with cached pinned Playwright Chromium
      (`setup-playwright`, `PLAYWRIGHT_VERSION` lockfile parity, and `warm-playwright` in
      `cache-warm.yaml`).
- [ ] **Palette ergonomics, `1x` interior mask reuse, & `u64` summed-area cost-aware work stealing
      (`4f`):**
  - Add gradient-bar stop selection/reordering, cyclic phase offset/animation (enforcing
    `prefers-reduced-motion` and a `<= 3 Hz` photosensitive flash-rate cap), and a client-only
    `"Progress Bar"` toggle under `General -> Display` (hiding `.status-bar-meter` only while
    preserving `.status-bar-alerts` and ARIA live announcements), reuse `1x` interior masks to skip
    interior allocation/traversal on `4x`–`4096x`, and guide `Renderer` work stealing and ETA
    (upgrading `4c-2`'s multi-tier status bar overall `%` from sample-weighted to
    iteration-cost-weighted) with a **`u64` summed-area table** (`128 x 64 = 64 KiB`, immune to
    `u32` overflow past `262k` iterations) tracking actual executed loop steps (excluding 0-step
    cardioid/bulb shortcuts) plus parent-to-child exponentially weighted moving-average rate
    inheritance.
- [ ] **Early escape-time fractals (`Burning Ship`, `Tricorn`) & `effectiveStrategy` (including
      Cantor-dust Julia `Scanline` auto-fallback) (`4g`):**
  - Add register-resident scalar + SIMD escape-time kernels for **Burning Ship** (upright conjugated
    recurrence `(|Re(z)| - i|Im(z)|)^2 + c` so it renders mast-up with bow on the left at $\theta =
    0$ under upward `+Im(c)`) and **Tricorn / Mandelbar**, paired with the shared
    `effectiveStrategy = Scanline` engine seam (enforced for non-holomorphic fractals and for
    totally disconnected Cantor-dust Julia sets detected via a bounded $z_0 = 0$ critical-orbit
    probe with main-cardioid/period-2 bulb short-circuit and `CycleDetector`), while keeping
    non-holomorphic `FloatExpJacobian` DE/3D shading, `Celtic`, `Multibrot`, and `Newton` in
    Phase 8.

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
- [ ] **Progressive pass sample reuse (top-left coarse alignment & 2D Sobol / R2 AA, extending
      `4d-2`'s integer pan-shift to Orbit/Photometric caches):**
  - Align coarse passes (`1/4096`..`1/4`) to top-left pixel centers (`origin + 0.5`) so coarse
    evaluations populate the `16 B/px` `1x` cache directly and `1x` skips already-evaluated
    coordinates (using stride-2 SIMD on even rows, cutting `1/4096`..`1x` compute by ~25%).
  - Replace redundant independent `4x`/`16x`/`64x` regular supersampling grids with a static-LUT
    progressive **2D low-discrepancy sequence (2D Sobol or Golden-Ratio R2)** backed by an on-demand
    memory-governed linear-RGB accumulator so every AA pass strictly appends new samples (~33% less
    AA compute, zero 8-bit rounding drift, zero regular-grid aliasing, and identical Phase 11 WebGPU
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

Pure-`S0` maintenance interlude ahead of Phases 6–11's multi-crate Rust expansion (`schema.rs`,
`fractal_runtime`, `fractal_desktop`, expanded kernels, `fractal_math`, `fractal_formula`,
`fractal_gpu`), reclaiming `tarski_core/src/` directory-stem headroom and eliminating cross-domain
AST re-parsing across CLI and LSP.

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
  - **Unified `test-support-dag` & `test-no-cross-test-import` (Rust, TypeScript, & Python):**
    Consume `FileFacts.imports` directly (deferred from post-`4a` to avoid a disposable
    pre-`FileFacts` import scanner) to ban cross-test `*_test.* -> *_test.*` imports across Rust,
    TypeScript, and Python (routing shared fixtures into `testing/`), forbid production imports of
    `*_test.*` / `*_test/**` / `**/tests/**` / `**/testing/**` and `testing/*_test.* -> testing/*`
    chains (bounding helper-test depth to `<= 1`), and verify Least-Common-Ancestor `testing/`
    scoping (`dir/testing/*` outside `*_test/` and `tests/` imported by `>= 2` distinct sibling test
    owners) across both CLI and live LSP diagnostics.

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
- [ ] **Lazy idle-worker progressive thumbnails, `IndexedDB` cache, & on-demand repo
      `gallery.json`:**
  - Add a low-priority `ThumbnailQueue` in `fractal_engine` scheduled strictly after the main canvas
    settles `1x` (or when workers are idle; cooperative `YieldBudget` on `wasm-single`), rendering
    visible Preset Gallery cards via `IntersectionObserver` (`1x` -> `4x` AA) and live
    `mandelbrot_map` mini-renders with the active palette/shading, backed by `IndexedDB` thumbnail
    caching.
  - Retire **all** checked-in static preset PNGs, `mandelbrot_map.png`, their `tEXt` framing-sync
    scaffolding, and `crates/fractal_state/examples/generate_assets/`, unify built-in presets with
    user-saved `bookmarks.json` inside `#presets-panel`, and support an expandable repo-hosted
    `gallery.json` fetched on demand via same-origin `'self'` CSP on GitHub Pages (transitioning
    gallery filters to a capped `Featured` tab plus family `<select>` once `> 4` fractal families
    exist).
- [ ] **Direct-to-disk server PNG exports & decoupled Save-Only Mode:**
  - Keep `fractal_engine` producing pure raw RGB pixel strips (`3 B/px`), using the small
    `#![forbid(unsafe_code)]` pure-Rust `png` crate in native host crates (`fractal_server`, Phase 7
    `fractal_desktop`, and Phase 11 CLI `fractal_gpu`—keeping OS persistence and streamed PNG export
    helpers Tokio-free for shared reuse, verified by exact Rust PNG round-trip decode tests in
    `just check`, and exposing a shared-library `fractal_explorer render` CLI subcommand directly on
    `fractal_server` so releases stay at 1 binary per OS in Phase 6) and native browser
    `CompressionStream("deflate")` / `OffscreenCanvas.convertToBlob` on `fractal_wasm`.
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

## Phase 7 — Native Rust Desktop App (`fractal_desktop`), `fractal_runtime`, & Headless CLI

Ship a pure-Rust native desktop host once Phase 5's 5-tab layout/Shading cache and Phase 6's OS
persistence/PNG exports settle—completing the four host archetypes (`page`, `server`, `desktop`, and
headless `cli`) so Phases 8–11 enforce pure-Rust state seams and land across all hosts
incrementally.

- [ ] **Shared Tokio-free `fractal_runtime`, event-driven `winit` + `wgpu` shell, & headless CLI:**
  - Extract `RenderHandle`, `Renderer`, and `ThreadWorker` out of `crates/fractal_server` (replacing
    `tokio::sync::Notify` with a generic wake callback) into a small zero-async `fractal_runtime`
    crate shared across `fractal_server`, `fractal_desktop`, and headless CLI.
  - Build `fractal_desktop` inside an isolated `[workspace] exclude` native workspace (preserving
    root `Cargo.lock` and `fractal_server` minimalism, with `release.yaml` desktop archives gated on
    feature parity) on `winit` + `wgpu` with an event-driven `winit::event_loop::ControlFlow::Wait`
    main loop (`0%` idle CPU/GPU; waking only on OS input, background `Renderer` dirty-tile events,
    or active overlay/palette animations—generalizing cleanly to separate-thread fixed-timestep
    physics for future `game-template` rewrites), uploading `SafeImage`'s `64x64` dirty tiles
    directly via `queue.write_texture(...)` onto a persistent `GPUTexture` with zero
    WebSocket/JS/WebView overhead, while inheriting the shared-library `render` CLI subcommand from
    Phase 6 so multi-OS releases remain strictly 1–2 binaries per OS (`fractal_explorer` +
    `fractal_desktop`) with no third standalone CLI binary.
- [ ] **Shared-device native Rust GUI, pure-Rust state/design-token contracts, & host-parity sync:**
  - Composite the native desktop UI on the **same `wgpu::Device` + `wgpu::Queue`** (eliminating GPU
    contention when Phase 11 plugs `< 16 ms` time-sliced `wgpu` compute into the same persistent
    `GPUTexture`), choosing between **`egui` (`egui-wgpu` + `egui::Painter` custom overlays)** for
    full studio parity (rich text editing for Phase 9 `BigFloat` inputs & Phase 10 Formula Editor,
    scroll panes, `AccessKit`) and a minimal hand-rolled WGSL instanced SDF 2D widget layer (closest
    to `game-template`'s custom canvas widgets), while keeping `fractal-explorer-ui`'s lean zero-dep
    HTML/CSS/TS UI intact for `page` and `server`.
  - Keep authoritative commands, presets, persistence (`fractal_state::schema`), and validation in
    pure Rust `fractal_state`, project a compact shared design-token contract
    (`tarski emit-contracts` -> CSS variables + Rust `Theme` struct) instead of building a custom
    CSS engine, wire desktop checks into `just` and CI, and update
    `wire-protocol-and-fractals/SKILL.md` and `.agents/review_overlay.md` so Phases 8–11 land across
    `page`, `server`, and `desktop` simultaneously.

---

## Phase 8 — Expanded Built-In Fractals, `FloatExp` $2\times 2$ Real Jacobians, & Smith Division

Expand register-resident native kernels across non-holomorphic folding and convergent root-finding
families ahead of deep-zoom perturbation and the general formula compiler.

- [ ] **Remaining non-holomorphic folding kernels, `Multibrot`, & `FloatExp` $2\times 2$ real
      Jacobians:** Add **Celtic** and integer-power **Multibrot** (building on `4g`'s **Burning
      Ship**, **Tricorn / Mandelbar**, and `effectiveStrategy = Scanline` seam, with Phase 10
      supporting arbitrary fold signs), and propagate a **shared-exponent `FloatExpJacobian`
      (`[f64; 4] + i32`)** across Burning Ship, Tricorn, and Celtic for $2\times 2$ real cotangent
      pullback $J_n^T z_n / |z_n|^2$ with rank-1 fold-pre-image zero-norm ($\|J_n^T z_n\| == 0$)
      guards so non-holomorphic DE and 3D normals never overflow past `10^-150` or produce
      `0/0 = NaN` spikes (updating Preset Gallery filters to a capped `Featured` tab plus family
      `<select>` once `> 4` fractal families land).
- [ ] **Overflow/zero-safe convergent Newton kernels:** Add built-in **Newton fractals** (`z^3 - 1`,
      `z^4 - 1`, canonical polynomials) using Smith scaled complex division with immediate
      zero-denominator/`NaN` bailout (guarding critical points such as $z_0 = 0$) and pre-image-safe
      two-step smooth plus deterministic canonical root-basin shading—updating `AGENTS.md` to permit
      guarded division in rational kernels.

---

## Phase 9 — `fractal_math`, Pinned-Window BLA, Dual-Orbit Julia Rebasing, & Deep Zoom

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

## Phase 10 — `fractal_formula`, $O(M)$ Forward-Mode AD, Soundness Analysis, & CPU Bytecode VM

Add a dedicated `fractal_formula` crate compiling user equations via $O(M)$ Forward-Mode Automatic
Differentiation to a register/SIMD CPU Bytecode VM (keeping 100% of GPU shader emission deferred to
Phase 11), paired with a wide Formula Drawer.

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

## Phase 11 — Browser WebGPU, Native Desktop `wgpu` Compute, Shader Codegen, & `fractal_gpu`

Consolidate 100% of GPU work at the end—accelerating built-in fractals, deep-zoom perturbation, `1x`
re-shading, and `fractal_formula` SSA DAGs across browser WebGPU and Phase 7's native `wgpu` desktop
host without WebSocket VRAM round-trips, `128 MiB` overflows, or TDR driver resets.

- [ ] **Co-located uniform browser WebGPU, native desktop `wgpu` compute, `BigFloat` orbit assist, &
      safe canvas switching:**
  - Run interactive browser GPU pixel rendering **100% uniformly in browser WebGPU** across both
    `src/web/` and `src/server/` (eliminating `48`-bit `df64` vs. `53`-bit `f64` seams and
    PCIe/WebSocket read-backs; on `src/server/`, `fractal_server` computes fast native 64-bit
    `BigFloat` `ReferenceOrbit` and BLA windows and streams those compact `~4 MiB` tables to browser
    WebGPU), while sharing the `[workspace] exclude` `fractal_gpu` native `wgpu` compute pipelines
    directly inside Phase 7's `fractal_desktop` (on its existing `wgpu::Device` + persistent
    `GPUTexture` without browser `128 MiB` storage-buffer caps) alongside headless CLI,
    multi-gigapixel exports, and `just check-deep` shader parity CI tests.
  - Present via a persistent 8-bit RGBA `GPUTexture` and UV-reprojection blit shader (extending
    `4d`'s 2D `OffscreenCanvas` reprojection to a GPU blit shader consuming the 108-byte frame
    header's `ack_seq`, `(surface_epoch, pan_x, pan_y)`, and `ViewportPose` `3x3` affine matrix for
    120–240 Hz gestures and 32-bit integer **2D storage textures** for 120 FPS `1x` re-shading,
    exempt from `128 MiB` storage-buffer caps), swapping dedicated 2D / WebGPU `<canvas>` elements
    inside `<div id="viewport-stage">` for seamless GPU toggling and `device.lost` CPU fallback.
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
