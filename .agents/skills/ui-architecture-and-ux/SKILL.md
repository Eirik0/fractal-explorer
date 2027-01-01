---
name: ui-architecture-and-ux
description: >-
  Use when editing frontend DOM layout, CSS styling, settings tabs, canvas controls, keyboard/mouse
  interaction, or accessibility under fractal-explorer-ui/.
---

# UI Architecture, Layout Stability, & UX

Follow these conventions for `fractal-explorer-ui/` so controls stay visually stable, accessible,
cleanly owned via `AppStateSnapshot` + `sync(state)`, and isolated under composite `tsc -b` `ESNext`
/ `DOM` / `WebWorker` boundaries.

## Multilayer `tsc -b` Architecture & 5-Tab Ownership

`fractal-explorer-ui/` compiles via composite `tsc -b` (`target/ts-build/`) in a diamond DAG:

- **`src/core_protocol/` (`ESNext`):** Pure `assert.ts`, generated `protocol_api.ts`,
  `pass_labels.ts` (`PASS_SPECS` single source of pass labels, weights, and
  `NATIVE_RESOLUTION_PASS_INDEX` verified against Rust `PASSES`), `transport_api.ts`
  (`ViewportPose`, `ViewportTelemetry`, `RenderProgressState` algebraic union `"empty"` /
  `"restarting"` / `"progress"` sharing `readonly active: boolean`, `RenderStatusSnapshot`
  decoupling `progress` from optional `viewport`, `IndicatorSettings`, `OverlayResize`),
  `render_transport.ts` (`RenderTransport`), `app_state_api.ts` (`AppStateSnapshot`,
  `PanelThemeState` bounds: `Opacity 0..100` default `50`, `Blur 0..16 px` default `4`,
  `Text Shadow 0..100` default `80`, `Border 0..100` default `20`), `app_state.ts` (`AppStateStore`
  including exhaustive `setFractal` and fail-fast panel theme integer-bound assertions,
  `AppStateView`), and `explorer_commands.ts` (`FRACTAL_FAMILY_LABELS` single-authority display map
  and `ExplorerCommands` coordinating `setFractalKind` + `CLIENT_RESET_VIEW` on fractal switches,
  `applyPreset(preset)` for resize-invariant `CLIENT_SET_VIEW` jumps via `AppStateStore.setFractal`
  with zero intermediate `CLIENT_RESET_VIEW` bounce, and `resetView()`, while live `cx`/`cy` updates
  preserve the current Julia camera pose).
- **`src/core_dom/` (`DOM`, refs `core_protocol` only):** `style.css` entry importing modular
  partials under `styles/` (`tokens.css`, `viewport.css`, `controls.css`, `settings.css`, `hud.css`,
  `media.css`), `hud_shell.ts` (`createExplorerHudShell` boot-to-ready shell owning `#settings-pane`
  anchoring, pre-`ServerInit` `StatusBarDom`, `WakeLockController`, and single-pass
  `formatRenderStatus` fan-out across both `src/server/main.ts` and `src/web/main.ts`),
  `explorer_ui.ts` (stateless single-phase `mountExplorerUi` returning `ExplorerUiHandle`
  (`{ setRenderStatus, dispose }`) unifying viewport, pointer, HUD, Preset Gallery, Diagnostics
  panel, status bar toast wiring, keyboard, and settings lifecycle, receiving immutable
  `ServerInit.presets` and a narrow `showToast` callback at mount time outside mutable
  `AppStateSnapshot`), `safe_url.ts` (`toSafeUrl()` validating static asset URLs for
  `setAttribute("src", toSafeUrl(...))` across Vite `assetsInlineLimit: 0`, strict `'self'` CSP,
  `node --test`, and `tarski` `ts-safe-url-sink`), `hud/` (`HudSurfaceCoordinator` keeping non-modal
  panels pinned on canvas clicks, delegating panel scroll persistence to single-owner
  `onBeforeClose`/`onAfterOpen` lifecycle hooks fired strictly around `.hidden` toggles, toggling
  `body.hud-panel-open` for mobile peek-sheet coordination, and closing panels via `Escape`, their
  toggle button, `P`, or `D`, restoring focus when focus was inside the closing panel;
  `status_alerts_dom.ts` (`createStatusAlertsDom` / `StatusAlertsDom` / `PersistentActionNotice`)
  owning `.status-bar-alerts` priority persistent reconnect/COI notices, auto-expiring ephemeral
  toasts, and one permanently mounted milestone-only `role="status"` / `aria-live="polite"` region
  arbitrated by an explicit `#liveRegionOwner` enum; `status_bar_dom.ts` (`createStatusBarDom` /
  `StatusBarDom` / `STATUS_SETTLE_HOLD_MS = 600`) composing `StatusAlertsDom` pre-`ServerInit` via
  `hud_shell.ts` as a bottom-center `pointer-events: none` standalone auto-hiding `360×24 px`
  frosted-glass `.ui-panel.status-bar-meter` (`contain: layout style paint`, steep-exponential
  `5% -> 100%` red-to-green translucent telescoping layers via dirty-checked CSP-safe `--tier-*`
  custom properties, box-free floating shadow-haloed `%` while rendering, holding bright settled
  emerald for `0.6 s` before fading out via `.auto-hidden` while staying visible if `Paused`, and
  lifting as a slim `18px` strip above mobile peek-sheets) above `--z-hud` via `--z-status: 15`;
  `render_status_format.ts` (pure DOM-free `formatRenderStatus` / `formatRenderProgress` for 1:1
  enabled-pass telescoping tiers, sample-weighted overall `%`, and empty visual settled labels while
  retaining `Ready at <pass>` assistive text; `formatViewReadout` for complex `centerLabel`
  (`a + bi` / `a - bi` with ASCII `-`), superscript scientific complex-plane `Scale`, always-visible
  `Angle`, and `resolutionLabel` (`width × height`)); `diagnostics_panel_dom.ts`
  (`createDiagnosticsPanelDom` / `DiagnosticsPanelDom`) opt-in title-free Diagnostics panel
  (`#diagnostics-panel`, `aria-label="Diagnostics"`, `D` shortcut and top-left Activity icon trigger
  in `#canvas-controls`, keyboard-focusable scroll-isolated `.diagnostics-body` with `tabIndex = 0`,
  `role="group"`, lazy closed-panel deferral flushed in `onAfterOpen` with dirty-checked viewport
  and per-pass updates plus `onBeforeClose` scroll saving) showing **Viewport** (`Center` as complex
  `a ± bi`, superscript scientific `Scale`, `Angle`, `Resolution`) and **Render** (live `Status` +
  compact 3-column in-place reconciled per-pass badge grid); `preset_gallery_dom.ts`
  (`createPresetGalleryDom`) curated title-free Preset Gallery (`aria-label="Presets"`, matching
  `#settings-pane`)—owning its `.preset-grid` `saveScroll`/`restoreScroll` state, staying open on
  preset clicks across both desktop and the `~45dvh` mobile peek-sheet, `All`/`Mandelbrot`/`Julia`
  filter pills driven by `FRACTAL_FAMILY_LABELS`, pinned filters with a scrolling `.preset-grid`,
  unwrapped `.preset-name`/`.preset-subtitle`, and static `16x` RGB thumbnails under
  `hud/presets/{mandelbrot,julia}/*.png` loaded with `loading="lazy"` before `src` via
  `new URL(..., import.meta.url).href` + `toSafeUrl()`, plus `shortcuts_dialog_dom.ts` `?` modal
  populated from `input/shortcut_registry.ts` and closed via `Escape`, `?`, backdrop click, or its
  `✕` `.dialog-close` button), `viewport.ts` (minimal surface exposing `getScale`, `setHighDpi`, and
  `dispose`—derive stage geometry from `#viewport-stage` plus `viewport.getScale()` rather than
  widening `Viewport`), `wake_lock.ts` (`WakeLockController` 4-state delayed-arm foreground Screen
  Wake Lock owning `visibilitychange`/`pagehide`/`pageshow` back-forward cache lifecycle), `input/`
  (`gesture_math.ts` pure stateless wheel/pinch/rotation/marquee math and `MarqueeRect`;
  `touch_gesture.ts` pure DOM-free `TouchGestureController` unifying touch pan-slop, pinch/handoff,
  and tap-zoom timing; `pointer_controller.ts` for zero-main-thread-`rAF`-hop integer backing-pixel
  pan (with fractional HiDPI remainder accumulation), `Ctrl+Drag` center-anchored rotation with
  `ctrlKey`-only `contextmenu` suppression leaving physical right-click untouched, `MessageChannel`
  zero-delay task-coalesced two-finger pinch+pan+rotate (routing pure parallel drags through integer
  pan), `ctrlKey` touchpad-pinch vs. mouse-wheel zoom, `dblclick`/`Alt+dblclick`, touch double-tap
  `2x` zoom in / two-finger single-tap `0.5x` zoom out, and `Shift+Drag` marquee zoom hidden below
  the `8 px` threshold; `marquee_dom.ts` for the CSP-safe `1 px` dashed red selection + `1 px` solid
  green aspect-ratio-matched prediction overlay inside `#viewport-stage`; `shortcut_registry.ts`;
  and `keyboard_controller.ts` for focus-scoped integer-pixel `Arrows`, `+`/`-`, `[`/`]`,
  `R`/`Home`, `P`, `D`, and `?`), and `settings/` tabs (including `coordinate_input_dom.ts` and
  `julia_map/`) reconciled idempotently from `AppStateStore` without touching `Worker` or
  `core_worker/`.
- **`src/core_worker/` (`WebWorker`, refs `core_protocol` only):** Generated `frame_api.ts`,
  `frame_decoder.ts` (`decodeFrame`, shared `decodeFrameHeader`, `isFrameSettled`), `compositor/`
  (`command_gate.ts`, `reprojection_math.ts`, `tile_uploader.ts`, `viewport_pose.ts`),
  `frame_presenter.ts` (thin 2-surface `0 ms` live dark-matte compositor with nearest-neighbor
  rendering and lockstep `(surfaceEpoch, panX, panY)` shifting), `presentation_pipeline.ts` (shared
  transport-agnostic worker pipeline), `overlay/` (`palette.ts`, pure Canvas-free temporal
  fade/trail ring `state.ts`, `renderer.ts`), `render_status_tracker.ts`
  (`WorkerRenderStatusTracker` copying header fields so decoded frame `ArrayBuffer`s are never
  pinned across idle periods), `worker_api.ts` (integer-tagged `0..3` main->worker + `4`
  `WORKER_RENDER_STATUS` worker->main), `worker_render_transport.ts`, and `worker_transport.ts`
  (minimal boundary-narrowing capsule with zero-allocation 4-line `isWorkerRenderStatus`).
- **`fractal-explorer-ui/index.html` + `src/server/` (`target/ui-dist`) & `src/web/`
  (`target/web-dist`):** One canonical shared `index.html` at the UI package root (linking
  `./src/core_dom/favicon.svg` and `./src/core_dom/style.css` directly with
  `build.assetsInlineLimit: 0` in `vite_config.ts` so Vite never emits CSP-blocked `data:` URIs);
  each host's `vite.config.ts` sets `root` to `fractal-explorer-ui/` and injects its `entryScript`
  (`./src/server/main.ts` vs. `./src/web/main.ts`). `src/server/` holds `workers/client_api.ts`
  (integer-tagged `10..12` worker-control & connection-status contracts), `connection_controller.ts`
  (300 ms flash-debounced badge state machine & lifecycle forwarding targeting
  `PersistentActionNotice`), `main.ts` (`createWorkerRenderTransport`, pre-`ServerInit`
  `createExplorerHudShell`, idempotent `ServerInit` reconciliation, and initial visibility sync),
  and `workers/client.ts` (`workers/tsconfig.json`, `FractalClientSession` WebSocket +
  `OffscreenCanvas` worker handling `WEBSOCKET_CLOSE_SUPERSEDED` (`4000`) preemption, bounded
  visible-only backoff, state-change-throttled `WorkerRenderStatus`, and `seq: 0` `CLIENT_RESIZE`
  replay).

Keep client-only preferences strictly off the WebSocket wire protocol and server render lifecycle:

- **General** (`core_dom/settings/general.ts`): client-only Panel Theme (`Opacity 0–100%` default
  `50%`, `Blur 0–16 px` default `4 px`, adaptive `Text Shadow 0–100%` default `80%`, `Border 0–100%`
  default `20%`, background/text pickers driving `--color-bg-opacity`, `--panel-blur`,
  `--panel-text-shadow-opacity`, `--panel-border-opacity`, `--color-bg-base`, `--color-fg`,
  translucent `--color-active-bg`, and adaptive `--panel-text-shadow`) and Display (HiDPI toggle via
  `Viewport`).
- **Fractal** (`core_dom/settings/fractal.ts`, `coordinate_input_dom.ts`, `julia_map/`): two-section
  layout—`#fractal-settings` (`Fractal`) hosting the server-owned fractal selector (routed through
  `ExplorerCommands.setFractalKind`, resetting the camera to each fractal's canonical default view
  while preserving `lastJulia` across switches), and `#fractal-parameters` (`Parameters`, toggled
  `.hidden` when Mandelbrot is selected) hosting the inline live 2D Mandelbrot $c$-map (centered
  `Mandelbrot c-map` title over a static Rust-rendered `240x240` RGB `Palette::default()`
  `mandelbrot_map.png`, zero TS escape-time math, CSS `--reticle-x`/`--reticle-y` crosshair,
  rAF-coalesced `<= 1` `store.setJuliaParams` per frame on pointer/touch drag, and 1-axis
  `Arrow`/`Shift+Arrow` fine nudging) and compact side-by-side decimal string `cx`/`cy` inputs (no
  1D range sliders, no Apply button).
- **Render** (`core_dom/settings/render.ts`): server-owned Render Strategy, Max Iterations
  (`1`–`10M` numeric input paired with a `1,000`–`10M` logarithmic slider via `sliderMin: 1_000`),
  Threads (with dynamic `maxThreads` bounds), and 13-pass Sampling ladder (Sampling-scoped 3-column
  `6–1–6` checkbox grid with centered full-row `1x` driven by `NATIVE_RESOLUTION_PASS_INDEX`,
  wrapped in a semantic `<fieldset class="setting-fieldset">`/`<legend>`).
- **Overlay** (`core_dom/settings/overlay.ts`): client-only three-group self-discovery layout in
  `index.html`—**Live Workers** (`#overlay-live-settings`: `Worker Cursors`, `Active Regions`),
  **Motion & Events** (`#overlay-fade-settings`: `Cursor Trails`, `Region Splits`,
  `Completed Regions`, and `Fade Duration` `0–4000 ms`, defaulting to `0 ms` under
  `prefers-reduced-motion: reduce`), and **Style** (`#overlay-style-settings`: `Color Mode`
  defaulting to `By Thread`, with `By Pass` and `Monochrome`—always enabled—and `High Contrast`,
  adding strictly inward `1 CSS px` dark inner box borders on regions `>= 4 CSS px` and `3 CSS px`
  dark backdrops behind trails and cursor rings)—with `High Contrast` and all 5 overlay toggles off
  by default, dispatched via `RenderTransport.sendIndicatorSettings` without cancelling active
  renders.
- **Colors** (`core_dom/settings/color.ts`): server-owned palette stops, hybrid discrete/smooth
  gradient bar matching `Palette::new` step quantization, in-place reconciled `aria-pressed`
  swatches inside a `role="group"` container, last-stop `Remove Color` lock, and persistent
  `Color`/`Steps` editor controls (`CLIENT_COLOR_SETTINGS`).

## Layout Stability & Visual Hierarchy

- **Prevent control drift under repeated clicks:** Anchor action buttons (`Add Color`,
  `Remove Color`) **above** variable-size or wrapping containers (such as the swatch list), and keep
  variable-height fractal parameters isolated on the `Fractal` tab (toggling `.hidden` on mounted
  controls instead of destroying focus) so switching fractals or adding stops never shifts sibling
  buttons under the pointer.
- **3:1 spacing hierarchy:** Group every multi-row setting inside `.setting-control` (`5px`
  intra-setting gap) inside a `<fieldset class="settings-group"><legend>...</legend></fieldset>`
  (`14px` inter-setting gap via `.settings-group` / `.settings-group-body`). Never add ad-hoc inner
  borders or per-setting margin hacks to distinguish controls.
- **Symmetrical grids, `--z-*` tokens, scroll-isolated panels, & clean CSS partials:** Keep
  `#viewport-stage` wrapping `#fractal-canvas` (`object-fit: cover` for zero-black deferred
  resizes), `#overlay-canvas`, and `.marquee-overlay`, keep `#settings-pane` free of `resize: both`
  with pinned `.tabs-header` and scroll-isolated `.tab-content` (matching `.floating-panel` /
  `.preset-grid` / `.diagnostics-body` with symmetric padding free of `scrollbar-gutter: stable` and
  full desktop `calc(100dvh - 80px - ...)` height), dock non-modal HUD panels into a `~45dvh`
  (`--mobile-sheet-height`) bottom peek-sheet on `<= 640px` viewports while lifting bottom-center
  `.status-bar` just above the sheet under `body.hud-panel-open` as a slim `18px` auto-hiding
  progress strip (preserving stacked notices and toasts), keep multi-toggle grids balanced (e.g.,
  `3`-column `6–1–6` sampling checkboxes and `3`-column Diagnostics pass grid), centralize stacking
  layers and glass tokens (`--color-bg-opacity: 50%`, `--panel-blur: 4px`,
  `--panel-text-shadow-opacity: 80%`, `--panel-border-opacity: 20%`, `--color-border`, translucent
  `--color-active-bg`, adaptive `--panel-text-shadow`, `--z-overlay`, `--z-marquee`, `--z-status`,
  `--z-hud` with `isolation: isolate` on `body`; use `hud` naming consistently with zero `chrome`
  identifiers) on `:root`, and place rules in their owning partial under `src/core_dom/styles/`
  following Recess property order (`css-property-order`) without `!important`.

## Unidirectional State, DOM Builders, `#private` Classes, & Teardown

- **DOM builder vs. math separation (`core_dom/settings/controls_dom.ts`, `*_dom.ts`, &
  `core_dom/settings/control_math.ts`):** `*_dom.ts` modules own **all** `document.createElement` /
  `createElementNS` calls (`eslint/no-restricted-properties`), while pure numerical/bitmask helpers
  live in `control_math.ts` and color math (`rgbToHex`/`hexToRgb` returning named `RgbColor`) lives
  in `color.ts`. Validate `<select>` membership with `options.find(...)` rather than unchecked `as`
  casts.
- **Controllable `sync(...)` handles & single `AppStateStore` owner:** Every stateful builder in
  `controls_dom.ts` and `coordinate_input_dom.ts` returns `{ element, sync }` and accepts an
  `AbortSignal`; programmatic `sync(...)` updates DOM values without firing `onChange` echoes. Every
  `mount*Settings` view returns `AppStateView` (`{ sync(state: AppStateSnapshot) }`) and writes only
  to `AppStateStore` (or `ExplorerCommands` for cross-cutting fractal-switch + view-reset commands,
  with zero direct `RenderTransport` calls inside tab views). `initializeSettingsController`
  subscribes both the mounted views and `bindTransportSync(store, transport)` once so `"local"`
  commits emit exact changed wire payloads while `"server"` commits (`applyServerInit`) reconcile
  DOM idempotently with zero echo messages, preserving client-local preferences and input focus.
- **ES2022 `#private` & `AbortController`:** Stateful classes (`AppStateStore`, `Viewport`,
  `ColorSettingsView`, `FramePresenter`, `OverlayRenderer`, `FractalClientSession`) use native
  ES2022 `#private` fields and methods with 4-band `PropertyDefinition`s above `constructor()`
  (`ts-class-encapsulation`) and register event listeners with `{ signal }` on an `AbortController`
  for deterministic `dispose()` teardown.
- **Worker & Canvas 2D isolation:** Keep `WebSocket` (`server/workers/client.ts`), binary frame
  decoding (`core_worker/frame_decoder.ts`), and `OffscreenCanvas` drawing
  (`core_worker/frame_presenter.ts`, `core_worker/overlay/renderer.ts`) under `WebWorker`
  `tsconfig`s (`"lib": ["WebWorker", "ESNext"]`, zero `document` or `window` globals), isolating
  boundary casts strictly to `core_worker/worker_transport.ts`.

## Accessibility, User-Preference Media Queries, & Strict CSP

- **Controls, WAI-ARIA tabs, keyboard hygiene, & media queries:** Keep `#viewport-stage`
  keyboard-focusable via `role="region"`, `tabindex="0"`, and `aria-label="Fractal viewport"` with
  inset `:focus-visible` styling, wire `#settings-pane`'s `.tabs-header` (horizontally scrollable
  under narrow/text-scaled viewports) / `.tab-button` / `.tab-content` via `settings/tabs_dom.ts`
  (`initializeSettingsTabs`, reading `aria-controls` directly with zero duplicate `data-tab-target`
  attributes, managing WAI-ARIA `tablist`/`tab`/`tabpanel`, roving `tabindex`, `aria-selected`,
  `ArrowLeft`/`ArrowRight`/`Home`/`End` navigation, and single-owner per-tab
  `saveActiveScroll`/`restoreActiveScroll` hooks), set explicit `type="button"` on non-submit
  buttons, `aria-label` on icon-only and swatch buttons, `aria-pressed` on swatches and preset
  filters, theme-reactive `:focus-visible` outlines via `var(--color-fg)`, scope canvas keyboard
  shortcuts so `INPUT`/`SELECT`/`TEXTAREA` and `contentEditable` block all shortcuts while
  `.ui-panel` / `<dialog>`, `<button>`, and `<a>` focus blocks canvas navigation (`Arrows`, `+`/`-`,
  `[`/`]`, `Home`) without hijacking `Ctrl`/`Meta`/`Alt` browser chords (and open modals block
  canvas commands, `P`, and `D` while keeping `?` able to close the modal), raise
  `@media (pointer: coarse)` hit targets to `>= 24–44px`, and honor `prefers-reduced-motion`,
  `prefers-reduced-transparency` (overriding `--color-bg: var(--color-bg-base)` and
  `backdrop-filter: none`), and `forced-colors` (including `.marquee-frame`, `.marquee-selection`,
  and `.julia-map-*`) in `src/core_dom/styles/media.css`.
- **Strict CSP & sink isolation:** The server enforces `Content-Security-Policy`
  (`default-src 'self'`, `script-src 'self' 'wasm-unsafe-eval'`, `worker-src 'self'`,
  `style-src 'self'`), `X-Content-Type-Options: nosniff`, and `Referrer-Policy: no-referrer`. Inline
  `<style>`, HTML `style="..."` attributes, `setAttribute("style", ...)`, `style.cssText`, and
  untrusted dynamic URL sinks (`ts-safe-url-sink`) are forbidden; pass static asset URLs through
  `toSafeUrl()` (`core_dom/safe_url.ts`), only use CSP-safe CSSOM `.style` mutations
  (`style.setProperty`, `style.backgroundColor`, `style.background`) for dynamic user
  colors/gradients, `:root` `--color-*` / `--panel-*` variables, `.marquee-overlay` `--marquee-*`
  coordinates, `.julia-map-reticle` `--reticle-*` coordinates, `.status-bar-tier` `--tier-*`
  properties, or `.diagnostics-pass` `--pass-progress` fills, and never put side effects inside
  `assert(...)` (`ts-no-side-effect-assert`).

## Verification

1. Fast iteration: `just check-tarski`, `just check-lint-ts`, `just check-lint-ts-ast`,
   `just check-types-ts`, and `just check-tests-ui`.
2. Tier-1 gate: `just fix` followed by `just check` (verifies Vite 8 Oxc `#private` mangling and
   `assert` stripping, `fractal-explorer-ui/tests/bundle_smoke/`, and `embed-assets`).
3. Tier-2 browser E2E gate: `just check-deep-browser` (or full `just check-deep`) exercises live
   headless Chromium (`fractal-explorer-ui/tests/e2e_browser/`) across strict-CSP `fractal_server`,
   COI service-worker threaded Wasm and blocked-SW single-threaded fallback, compositor pixel diffs,
   desktop/mobile layout & a11y geometry, interactive gestures/shortcuts, and two-tab preemption.
