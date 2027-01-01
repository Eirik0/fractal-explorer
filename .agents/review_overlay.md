# Project Review Rubric Overlay (`fractal-explorer`)

Declarative domain-specific checks merged into `review-loop` tactical lenses via
`[review].overlay_path` in `project.toml`.

## core-correctness-and-verification

- **Domain companion views & RFC-1857 drop order:** Preserve `RenderConfig`, `FrameUpdate`,
  `FrameCursor`, `TaskContext`, `TaskControl`, `SafeImage` / `SafeImageView` / `DirtyTileBatch`
  borrow-splitting views, `Option<Product>` `ViewportState`, `RenderHandle` / `mount*Settings`
  facades, and destruction order across `InstanceLockGuard`, `ThreadWorker`, and `Renderer`
  (`workers` declared before `receiver`).
- **Entry boundaries & crate DAG:** Enforce `fractal_core` <- `fractal_engine` <- `fractal_state` <-
  `fractal_server` / `fractal_wasm`, single-boundary wire parsing in
  `crates/fractal_state/src/wire.rs` (`ClientCommand` `TryFrom` + `PassMask::try_new`), `256 KiB`
  `WebSocketUpgrade` caps, `crates/fractal_server/src/server/auth.rs`
  `Host`/`Origin`/cookie/COOP/COEP/CORP validation, and audited `#[expect(unsafe_code)]` confined
  strictly to `crates/fractal_engine/src/fractals/simd.rs` and `crates/fractal_wasm/src/`.
- **Host encapsulation, property suites, & cross-boundary naming:** Keep `fractal_server`
  `[[bin]]`-only (confining ephemeral `127.0.0.1:0` loopback and temp-dir tests to
  `crates/fractal_server`), maintain bounded `proptest` / `fast-check` / `Hypothesis` property and
  stateful-trace oracles (`< 2.0 s` debug `just check`, deeper sweeps under
  `--release --features deep-tests`), audit `.cargo/mutants.toml` exclusions strictly to principled
  non-behavioral cases, and verify Rust/TypeScript wire and frame parity
  (`encode_frame`/`decodeFrame`/`decodeFrameHeader`, `pack_tile_width_step`/`unpackTileWidth`/
  `unpackTileStep`, `encode_frame_ack`/`decode_frame_ack`/`encodeFrameAck`,
  `binary-frames.golden.json`, `cartesian-space.golden.json`,
  `seq`/`acknowledged_seq`/`acknowledgedSeq`, `pass_index`/`passIndex`,
  `completed_passes`/`completedPasses`, `enabled_passes`/`enabledPasses`,
  `pass_progress`/`passProgress`, `viewport_pose`/`centerX`/`centerY`/`scaleInv`/`rotation`,
  `TransformView` (`pan?`/`anchored?`) / `SetView`, `max_iterations`/`maxIterations`,
  `pass_mask`/`passMask`, `render_id`/`renderId`, `surface_epoch`/`surfaceEpoch`, `pan_x`/`panX`,
  `pan_y`/`panY`, `workers`, `splits`, `completed`, `tiles`, `presets`,
  `PresetDescriptor`/`PresetView`, `FRAME_HEADER_WORDS` (`27`), `FRAME_PASS_PROGRESS_OFFSET_WORDS`
  (`20`), `PASS_PROGRESS_WORDS` (`4`, zero-padded trailing 3 bytes verified at compile time in Rust
  and fail-fast asserted in TS), `FRAME_SURFACE_EPOCH_WORD` (`24`), `FRAME_PAN_X_WORD` (`25`),
  `FRAME_PAN_Y_WORD` (`26`), `FRAME_SLOT_HEADER_WORDS` (`32`), `MAX_TRANSFORM_LOG_SCALE`,
  `MAX_ZOOM_STEP`, `MAX_ZOOM_STEPS`, `MIN_PIXEL_ULP_MULTIPLIER`, `ROTATED_MIN_PIXEL_ULP_MULTIPLIER`,
  `ACTIVE_WORKER_WORDS`/`OVERLAY_RECT_WORDS`/`NO_CURSOR_COORD`/ `TILE_STEP_SHIFT`/`TILE_WIDTH_MASK`,
  `WORKER_RENDER_STATUS` (`4`), and `PASS_SPECS` Rust `PASSES` parity) across `wire.rs`,
  `presets.rs`, `frame_codec.rs`, `crates/fractal_wasm/src/abi.rs`, `render/config.rs`, `*_api.ts`,
  `worker_transport.ts`,
  `fractal-explorer-ui/src/server/{connection_controller.ts,main.ts,workers/**}`,
  `fractal-explorer-ui/src/web/{coi_bootstrap.ts,runtime/**,workers/**}`,
  `fractal-explorer-ui/src/core_protocol/explorer_commands.ts`,
  `fractal-explorer-ui/src/core_dom/{explorer_ui.ts,hud_shell.ts,safe_url.ts}`,
  `fractal-explorer-ui/src/core_dom/{hud/**,input/**,settings/**}`, and
  `crates/fractal_core/src/cartesian_space.rs` (`ViewportView`) and
  `crates/fractal_engine/src/fractals/model.rs` (`Fractal::default_view`). Do not spend review
  findings on subjective identifier-naming nitpicks that are already governed mechanically by
  Stratum `S0` `[naming]` (`identifier-subword`, `filename-reserved-test-segment`) and
  `.cspell.json` (`minWordLength: 3`); restrict naming findings strictly to genuine wire/contract
  mismatches or misleading semantic inversions.

## systems-concurrency-math

- **Escape-time & progressive-render hot paths:** Audit `fractals/simd.rs`, `fractals/scalar.rs`,
  `supersample`, border-trace loops, `DirtyTileBatch` pixel writes and monotonic `tile_steps`
  `fetch_min` updates (at most 7 atomic RMWs per tile across power-of-two `1..=64`, zero per-pixel
  atomics), `PackedCellGrid` 2-bit packing, two-tier `1/4096..1x` and `4x..4096x` stage scheduling
  with `64 px`-aligned coarse partitions/splits and single-byte `TaskControl` deferred
  `SplitWhenFine -> INTERRUPT_SPLIT` handoff on entering `step == 1`, `RenderWork::split`,
  `YieldBudget` / `StepOutcome::Yield`, `RenderPass::samples_remaining`,
  `fractal_state/src/frame_codec.rs` (`encode_frame_header_words`, `pack_tile_width_step`) <->
  `core_worker/{frame_decoder,frame_presenter,presentation_pipeline,compositor/*}.ts` 108-byte
  rotational pose + 13-pass progress + `(surface_epoch, pan_x, pan_y)` header, `SafeImage`
  in-place/copy lossless integer pan-shift (`shift_in_place`/`new_shifted_from`) with zeroed exposed
  margins, cleared dirty-tile bits, straddling `tile_steps == 1` protection, and `ValidRects`
  (`restore_to_published` clamped to published passes) / `decompose_exposed_regions` disjoint
  `64`-aligned bulk + fringe scheduling, `FrameState::is_in_coarse_first_pass` holding strictly the
  render's initial coarse pass (`passes.first_pass()`), `64x64` same-step 2D-merged `DirtyTile` word
  strides, `FrameCursor::poll_with_wake` + edge-triggered `SeqCst` Dekker `FrameWakeLatch` +
  single-pass `Acquire`/`Release` `samples_remaining`-before-`current_pass` snapshot with lock-free
  streaming `SafeImage::append_rect_strided_le_bytes` encoding outside `Mutex<SharedFrameState>`,
  exclusive `Arc::get_mut` reuse in `ViewportState::acquire_writable_image` (`reset_tile_metadata`
  zero-clear when `1/4096` is enabled, `clear()` otherwise, paired with `mark_written_dirty`
  reconnect safety), `EMPTY_WORDS` reuse, bounded `1`-slot `render_id` preemption (`<= 2` in-flight
  frames strictly on `render_id` change, steady-state `1`-in-flight) `tokio::sync::watch`
  `FrameAckGate` back-pressure paired with bounded (`<= 2`) pre-epoch fast-ACK holding and
  `"arm-if-idle"` continuous-gesture barriers in `server/workers/client.ts` and leading-edge spatial
  dispatch from idle in `WorkerCommandGate`, single state ownership across `main.rs` /
  `RenderHandle` / `Renderer` / `RenderCoordinator` (`coordinator/{command,scheduler}.rs`) /
  `FrameState` / `SafeImage` / `Viewport` / `AppStateStore` / `PresentationPipeline` /
  `server/workers/client.ts` / `web/workers/presenter.ts` (via zero-waiver
  `core_worker/render_status_tracker.ts` `WorkerRenderStatusTracker` ignoring stale-size frames
  dropped by `FramePresenter` and coalescing frame status updates onto `rAF`), explicit
  `CloseFrame(4000)` multi-tab preemption in `fractal_server` (draining `&mut receiver` up to
  `WEBSOCKET_CLOSE_HANDSHAKE_TIMEOUT` so Windows/POSIX TCP `RST` cannot wipe `CloseFrame(4000)`
  under in-flight client commands) paired with visibility/focus-gated backoff reconnect,
  `rAF`-coalesced state-change-throttled `WorkerRenderStatus`, and cached `CLIENT_RESIZE` replay in
  `src/server/workers/client.ts`, ascending lowest-slot worker allocation in `RenderCoordinator`
  paired with lazy high-water compute-worker spawning (`WEB_SPAWN_COMPUTE_WORKERS`) in `src/web/`,
  dual-host `fractal_wasm` shared-memory `WasmCommandRing`, `SharedFrameSlot`
  (`READY -> READING -> EMPTY`, `drain_before_reallocate` returning `cancelled_ready` for
  `FrameState::rollback_last_publish`, shared `decodeFrameHeader`, uncapped growable
  `Vec<AtomicU32>` telemetry slices via `FRAME_SLOT_HEADER_WORDS = 32` dynamic linear-memory byte
  offsets, thin 2-surface `0 ms` live dark-matte `FramePresenter` + `TileSurfaceUploader` direct
  `<= 960 KiB` strip and lazily allocated `<= 480 KiB` coarse-scratch blits with zero full-res CPU
  `ImageData` shadow buffer under `imageSmoothingEnabled = false`, and deferred zero-black canvas
  resize committing on the first matching-size pixel frame while still acknowledging discarded
  stale-size frames), `initSecondaryWorkerTls` (`__stack_pointer` + `__wasm_init_tls` before Rust
  `extern "C"` calls, zero `worker.terminate()`), `LinearMemoryViews` refresh across `memory.grow`,
  `256 MiB` `governedMaxPixels` negotiation, `stepCooperativeSlice` (crossing 2-stage handoff within
  one budget) + `ackCooperativeFrame` cooperative fallback, `CartesianSpace` Tell-Don't-Ask mutation
  surface (`from_view`/`transform_view`/`set_view`/`set_image_size`, with `from_view`, `set_view`,
  and `set_image_size` sharing `scale_envelope` clamping so representable centers survive cross-DPR
  poses, and `RenderCoordinator` initializing and resetting views via `Fractal::default_view`),
  opaque `RotatedRow` scanline hoisting (keeping unrotated `rotation == 0.0` on the row-hoisted `cy`
  SIMD fast path and rotated views on plain `*`/`+` with zero software `libm::fma`), square-pixel,
  upward `+Im(c)`, resize, and 4-corner `f64` ULP-floor math, and require Tier-3 diff-scoped
  `just check-mutants` before Round-1 `review-loop` when non-trivial numerical, concurrency, kernel,
  or wire-validation logic changes under `crates/`.

## ui-layout-css-a11y

- **Viewport stage, HUD surfaces, rich navigation, & 5-tab settings drawer:** Keep `#viewport-stage`
  (`tabindex="0"`) wrapping `#fractal-canvas` (`object-fit: cover`), `#overlay-canvas`, and
  `.marquee-overlay` (`--z-marquee`, CSP-safe `--marquee-*` custom properties in
  `core_dom/input/marquee_dom.ts`, with pure wheel/pinch/rotation/marquee math and `MarqueeRect` in
  `core_dom/input/gesture_math.ts`, `Ctrl+Drag` center-anchored rotation suppressing `contextmenu`
  strictly when `event.ctrlKey` is true so physical right-click stays untouched, and shared input
  test shims in `core_dom/input/testing/fake_dom.ts`), keep `core_dom/styles/` modular with
  `--z-hud`, customizable frosted-glass panel theme defaults in `app_state_api.ts` (`Opacity 0..100`
  default `50%`, `Blur 0..16 px` default `4 px`, adaptive `Text Shadow 0..100` default `80%`,
  `Border 0..100` default `20%`, normalized at `controls_dom.ts` and fail-fast asserted in
  `app_state.ts`), translucent `--color-active-bg` and adaptive `--panel-text-shadow` tokens (with
  OS `prefers-reduced-transparency` and `forced-colors` forcing solid opaque fallbacks with zero
  blur/shadow), `>= 24–44px` `@media (pointer: coarse)` hit targets, and a `~45dvh`
  (`--mobile-sheet-height`) `@media (max-width: 640px)` bottom peek-sheet (matching
  `.ui-panel:where(#settings-pane)` so edge border resets beat `.ui-panel` specificity, lifting
  bottom-center `.status-bar` right above the sheet under `body.hud-panel-open` as a slim `18px`
  auto-hiding meter strip while keeping stacked notices/toasts visible; zero `chrome` identifiers,
  zero `resize: both` lock-in or `scrollbar-gutter: stable` asymmetry on `#settings-pane` /
  `.preset-grid` / `.diagnostics-body`), keep `core_dom/hud_shell.ts` (`createExplorerHudShell`
  owning boot-to-ready `StatusBarDom`, `WakeLockController`, `#settings-pane` anchoring, and
  single-pass `formatRenderStatus` fan-out wrapping stateless `mountExplorerUi` in
  `core_dom/explorer_ui.ts` returning `ExplorerUiHandle` `{ setRenderStatus, dispose }`) registering
  marquee `Escape` cancellation before `HudSurfaceCoordinator` (`core_dom/hud/`) so cancelling a
  marquee never dismisses an open panel while non-modal panels stay pinned on canvas clicks, and
  delegate panel scroll persistence to single-owner `onBeforeClose`/`onAfterOpen` lifecycle hooks
  fired around `.hidden` toggles, uniform inline `<svg>` `.hud-icon` triggers in `index.html`, the
  pre-`ServerInit` bottom-center auto-hiding progress dock (`core_dom/hud/status_bar_dom.ts`,
  `createStatusBarDom` / `STATUS_SETTLE_HOLD_MS = 600` composing sibling
  `core_dom/hud/status_alerts_dom.ts` with `PersistentActionNotice`, `.status-bar-alerts`, and one
  permanently mounted milestone-only `role="status"` / `aria-live="polite"` region arbitrated by
  `#liveRegionOwner` above `--z-hud` via `--z-status: 15`, backed by orthogonal
  `RenderStatusSnapshot` `{ progress, viewport? }` and pure `core_dom/hud/render_status_format.ts`
  with a narrow `showToast` callback into `mountExplorerUi`, rendering a `pointer-events: none`
  `360×24 px` `contain: layout style paint` steep-exponential (`5% -> 100%`) translucent
  red-to-green glass `.ui-panel.status-bar-meter` using dirty-checked CSP-safe `--tier-*` custom
  properties that shows immediately on render start, holds bright settled emerald for `0.6 s` before
  fading out via `.auto-hidden`, and stays visible while `Paused`), the opt-in title-free
  Diagnostics panel (`core_dom/hud/diagnostics_panel_dom.ts`, `createDiagnosticsPanelDom`,
  `#diagnostics-panel`, `aria-label="Diagnostics"`, `D` shortcut and top-left `#diagnostics-button`
  Activity icon in `#canvas-controls`, keyboard-focusable scroll-isolated `.diagnostics-body`
  (`tabIndex = 0`) with lazy closed-panel deferral flushed in `onAfterOpen` + dirty-checked
  viewport/pass updates and `onBeforeClose` scroll saving, displaying **Viewport** complex `Center`
  `a ± bi` with ASCII `-`, superscript scientific `Scale`, `Angle`, and `Resolution` plus **Render**
  live `Status` and a 3-column in-place reconciled per-pass grid), the title-free curated Preset
  Gallery (`core_dom/hud/preset_gallery_dom.ts`, `createPresetGalleryDom`, `aria-label="Presets"`
  matching `#settings-pane`, `P` shortcut, `All`/`Mandelbrot`/`Julia` filter pills backed by
  `FRACTAL_FAMILY_LABELS` and exhaustive `resolvePresetThumbnailUrl`, pinned filters with
  `saveScroll`/`restoreScroll`, unwrapped `.preset-name`/`.preset-subtitle`,
  `presets/{mandelbrot,julia}/*.png` with `loading="lazy"` before `src` via `toSafeUrl()`, staying
  open on preset clicks across both desktop and the `~45dvh` mobile peek-sheet, routing jumps
  through `ExplorerCommands.applyPreset` -> `AppStateStore.setFractal` for resize-invariant
  `CLIENT_SET_VIEW` without `CLIENT_RESET_VIEW` bounce, and verified 1-to-1 against Rust `PRESETS`
  and emitted Vite bundles in `static_assets_test.ts` and `server_main_test.ts`), and the `?`
  shortcuts modal (`shortcuts_dialog_dom.ts` + `shortcut_registry.ts`) restores focus cleanly on
  close, keep `Viewport` minimal (zero unnecessary getters/setters; derive stage metrics from
  `#viewport-stage` + `Viewport.getScale()`), keep keyboard shortcuts focus-scoped in two tiers
  (block all shortcuts including `R`, `P`, `D`, and `?` on editable form controls
  `INPUT`/`SELECT`/`TEXTAREA`/`contentEditable`, block canvas commands, `P`, and `D` while a modal
  dialog is open, and additionally block canvas navigation `Arrows`, `+`/`-`, `[`/`]`, and `Home`
  when focus is on `<button>`, `<a>`, or inside `.ui-panel` / `<dialog>`), keep the `General`,
  `Fractal` (two-section `#fractal-settings` + `#fractal-parameters` hidden on Mandelbrot, centered
  `Mandelbrot c-map` title), `Render` (using `MAX_ITERATIONS = 10_000_000`, a decoupled `1,000`
  log-slider floor while preserving wire/input `MIN_ITERATIONS = 1`, and a native
  `<fieldset>`/`<legend>` `Sampling:` group laid out as a Sampling-scoped 3-column `6–1–6` grid with
  centered full-row `1x`), `Overlay` (`Live Workers` -> `Motion & Events` -> `Style`, defaulting
  `Color Mode` to `By Thread`), and `Colors` (`role="group"` swatch list with `aria-pressed` states)
  tabs layout-stable with `settings/tabs_dom.ts` (`aria-controls`-driven WAI-ARIA
  `tablist`/`tab`/`tabpanel` roving `tabindex`, `ArrowLeft`/`ArrowRight`/`Home`/`End` navigation,
  pinned horizontally scrollable `.tabs-header`, and scroll-isolated `.tab-content` owning per-tab
  `saveActiveScroll`/`restoreActiveScroll`) when adding/removing palette stops or switching
  Mandelbrot/Julia parameters (routing fractal switches through `ExplorerCommands.setFractalKind` so
  `CLIENT_FRACTAL_SETTINGS` precedes `CLIENT_RESET_VIEW` while live `cx`/`cy` updates preserve the
  Julia camera pose; keeping zero TS escape-time math by backing `settings/julia_map/` with a static
  Rust-rendered RGB `Palette::default()` `mandelbrot_map.png` loaded via `toSafeUrl()` +
  `setAttribute("src", ...)`, CSS `--reticle-*` crosshair, rAF-coalesced `<= 1`
  `store.setJuliaParams` per frame, 1-axis `Arrow`/`Shift+Arrow` fine nudging, and compact decimal
  `cx`/`cy` inputs in `settings/coordinate_input_dom.ts` with zero 1D range sliders), keeping
  client-only theme/overlay toggles out of `fractal_state` wire messages and isolating
  `fractal-explorer-ui/src/core_worker/`, `fractal-explorer-ui/src/server/workers/**`, and
  `fractal-explorer-ui/src/web/{runtime/**,workers/**}` from DOM globals while keeping
  `prefers-reduced-motion` `fadeDurationMs: 0` overlay defaults, live contextual reconnect notices
  in `#status-bar` on `src/server/`, and `Threads: 1` fallback sliders disabled with inline +
  dismissible `#status-bar` notices on `src/web/`.

## analyzers-and-agentic

- **UI vs. config/test scoping:** Keep `.oxlintrc.json` DOM restrictions
  (`eslint/no-restricted-properties`) scoped to `fractal-explorer-ui/**/*` (exempting `*_dom.ts` for
  `createElement*` and UI tests), `eslint/no-restricted-globals` (`document`, `window`) scoped to
  `fractal-explorer-ui/src/core_worker/**/*.ts`, `fractal-explorer-ui/src/server/workers/**/*.ts`,
  and `fractal-explorer-ui/src/web/{runtime/**/*.ts,workers/**/*.ts}`, and native `tarski_core` TS
  AST rules (`ts-identifier-case` object keys on `*.config.*`, `ts-pure-api-contract` `"contract"`
  on `*_api.ts` and `"consumer"` on other non-test/non-config modules, plus `[naming]`
  `identifier-subword` (AST identifiers, directory segments, and repo filenames) and
  `filename-reserved-test-segment`) free of project-specific paths (project-subtree
  `[[naming.scoped]]` rules live strictly in `project.toml`). Skip subjective naming nitpicks
  already enforced mechanically by `S0` `[naming]` + `cspell`.
