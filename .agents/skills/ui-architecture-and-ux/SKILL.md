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
  `transport_api.ts`, `render_transport.ts` (`RenderTransport`), `app_state_api.ts`
  (`AppStateSnapshot`, `MIN_PANEL_OPACITY = 50`, `MAX_PANEL_OPACITY = 100`,
  `DEFAULT_PANEL_OPACITY = 80`), `app_state.ts` (`AppStateStore` including exhaustive `setFractal`
  and fail-fast panel opacity contract assertions, `AppStateView`), and `explorer_commands.ts`
  (`FRACTAL_FAMILY_LABELS` single-authority display map and `ExplorerCommands` coordinating
  `setFractalKind` + `CLIENT_RESET_VIEW` on fractal switches, `applyPreset(preset)` for
  resize-invariant `CLIENT_SET_VIEW` jumps via `AppStateStore.setFractal` with zero intermediate
  `CLIENT_RESET_VIEW` bounce, and `resetView()`, while live `cx`/`cy` updates preserve the current
  Julia camera pose).
- **`src/core_dom/` (`DOM`, refs `core_protocol` only):** `style.css` entry importing modular
  partials under `styles/` (`tokens.css`, `viewport.css`, `controls.css`, `settings.css`, `hud.css`,
  `media.css`), `explorer_ui.ts` (`mountExplorerUi` unifying viewport, pointer, HUD, Preset Gallery,
  keyboard, and settings lifecycle across both `src/server/main.ts` and `src/web/main.ts`, receiving
  immutable `ServerInit.presets` at mount time outside mutable `AppStateSnapshot`), `safe_url.ts`
  (`toSafeUrl()` validating static asset URLs for `setAttribute("src", toSafeUrl(...))` across Vite
  `assetsInlineLimit: 0`, strict `'self'` CSP, `node --test`, and `tarski` `ts-safe-url-sink`),
  `hud/` (`HudSurfaceCoordinator` keeping non-modal panels pinned on canvas clicks, delegating panel
  scroll persistence to single-owner `onBeforeClose`/`onAfterOpen` lifecycle hooks fired strictly
  around `.hidden` toggles, toggling `body.hud-panel-open` for mobile peek-sheet `.status-pill`
  coordination, and closing panels via `Escape`, their toggle button, or `P`, restoring focus when
  focus was inside the closing panel; `preset_gallery_dom.ts` (`createPresetGalleryDom`) curated
  Preset Gallery—owning its `.preset-grid` `saveScroll`/`restoreScroll` state, staying open on
  preset clicks across both desktop and the `~45dvh` mobile peek-sheet, `All`/`Mandelbrot`/`Julia`
  filter pills driven by `FRACTAL_FAMILY_LABELS`, pinned header/filters with a scrolling
  `.preset-grid`, unwrapped `.preset-name`/`.preset-subtitle`, and static `16x` RGB thumbnails under
  `hud/presets/{mandelbrot,julia}/*.png` loaded with `loading="lazy"` before `src` via
  `new URL(..., import.meta.url).href` + `toSafeUrl()`, plus `shortcuts_dialog_dom.ts` `?` modal
  populated from `input/shortcut_registry.ts` and closed via `Escape`, `?`, backdrop click, or its
  `✕` `.dialog-close` button), `status_pill_dom.ts` (viewport-level floating `.status-pill`
  factories with isolated ARIA `role="status"` live regions), `viewport.ts` (minimal surface
  exposing `getScale`, `setHighDpi`, and `dispose`—derive stage geometry from `#viewport-stage` plus
  `viewport.getScale()` rather than widening `Viewport`), `wake_lock.ts` (`WakeLockController`
  4-state delayed-arm foreground Screen Wake Lock owning `visibilitychange`/`pagehide`/`pageshow`
  back-forward cache lifecycle), `input/` (`gesture_math.ts` pure stateless
  wheel/pinch/rotation/marquee math and `MarqueeRect`; `touch_gesture.ts` pure DOM-free
  `TouchGestureController` unifying touch pan-slop, pinch/handoff, and tap-zoom timing;
  `pointer_controller.ts` for rAF-coalesced pan, `Ctrl+Drag` center-anchored rotation with
  `ctrlKey`-only `contextmenu` suppression leaving physical right-click untouched, two-finger
  pinch+pan+rotate, `ctrlKey` touchpad-pinch vs. mouse-wheel zoom, `dblclick`/`Alt+dblclick`, touch
  double-tap `2x` zoom in / two-finger single-tap `0.5x` zoom out, and `Shift+Drag` marquee zoom
  hidden below the `8 px` threshold; `marquee_dom.ts` for the CSP-safe `1 px` dashed red selection +
  `1 px` solid green aspect-ratio-matched prediction overlay inside `#viewport-stage`;
  `shortcut_registry.ts`; and `keyboard_controller.ts` for focus-scoped `Arrows`, `+`/`-`, `[`/`]`,
  `R`/`Home`, `P`, and `?`), and `settings/` tabs (including `coordinate_input_dom.ts` and
  `julia_map/`) reconciled idempotently from `AppStateStore` without touching `Worker` or
  `core_worker/`.
- **`src/core_worker/` (`WebWorker`, refs `core_protocol` only):** Generated `frame_api.ts`,
  `frame_decoder.ts` (`decodeFrame`, `isFrameSettled`), `frame_presenter.ts`, `overlay/`
  (`palette.ts`, pure Canvas-free temporal fade/trail ring `state.ts`, `renderer.ts`),
  `worker_api.ts` (integer-tagged `0..3` main->worker + `4` `WORKER_RENDER_ACTIVITY` worker->main),
  `worker_render_transport.ts`, and `worker_transport.ts` (`parseWorkerRenderActivity`).
- **`fractal-explorer-ui/index.html` + `src/server/` (`target/ui-dist`) & `src/web/`
  (`target/web-dist`):** One canonical shared `index.html` at the UI package root (linking
  `./src/core_dom/favicon.svg` and `./src/core_dom/style.css` directly with
  `build.assetsInlineLimit: 0` in `vite_config.ts` so Vite never emits CSP-blocked `data:` URIs);
  each host's `vite.config.ts` sets `root` to `fractal-explorer-ui/` and injects its `entryScript`
  (`./src/server/main.ts` vs. `./src/web/main.ts`). `src/server/` holds `workers/client_api.ts`
  (integer-tagged `10..12` worker-control & connection-status contracts), `connection_controller.ts`
  (300 ms flash-debounced badge state machine & lifecycle forwarding), `main.ts`
  (`createWorkerRenderTransport`, idempotent `ServerInit` reconciliation, initial visibility sync,
  and live contextual `.status-pill` via `createActionStatusPill`), and `workers/client.ts`
  (`workers/tsconfig.json`, `FractalClientSession` WebSocket + `OffscreenCanvas` worker handling
  `WEBSOCKET_CLOSE_SUPERSEDED` (`4000`) preemption, bounded visible-only backoff, and `seq: 0`
  `CLIENT_RESIZE` replay).

Keep client-only preferences strictly off the WebSocket wire protocol and server render lifecycle:

- **General** (`core_dom/settings/general.ts`): client-only Panel Theme (`80%` AA-contrast default
  opacity clamped to `[MIN_PANEL_OPACITY = 50, MAX_PANEL_OPACITY = 100]`, background, foreground CSS
  vars driving adaptive `--color-border` and `--color-active-bg` tokens) and Display (HiDPI toggle
  via `Viewport`).
- **Fractal** (`core_dom/settings/fractal.ts`, `coordinate_input_dom.ts`, `julia_map/`):
  server-owned fractal selector (routed through `ExplorerCommands.setFractalKind`, resetting the
  camera to each fractal's canonical default view while preserving `lastJulia` across switches),
  plus an inline live 2D Mandelbrot $c$-map backed by a static Rust-rendered `240x240` RGB
  `Palette::default()` `mandelbrot_map.png` (zero TS escape-time math, CSS
  `--reticle-x`/`--reticle-y` crosshair, rAF-coalesced `<= 1` `store.setJuliaParams` per frame on
  pointer/touch drag, and 1-axis `Arrow`/`Shift+Arrow` fine nudging) and compact side-by-side
  decimal string `cx`/`cy` inputs (no 1D range sliders, no Apply button).
- **Render** (`core_dom/settings/render.ts`): server-owned Render Strategy, Max Iterations
  (`1`–`10M` numeric input paired with a `1,000`–`10M` logarithmic slider via `sliderMin: 1_000`),
  Threads (with dynamic `maxThreads` bounds), and 12-pass Sampling ladder (`4x3` checkbox grid
  wrapped in a semantic `<fieldset class="setting-fieldset">`/`<legend>`).
- **Overlay** (`core_dom/settings/overlay.ts`): client-only `Overlays` (`Color Mode` — always
  enabled — `High Contrast`, `Render Indicator`, `Active Regions`) and `Fading Overlays`
  (`Cursor Trails`, `Split Indicator`, `Completion Indicator`, and `Fade Duration` `0–4000 ms`,
  defaulting to `0 ms` under `prefers-reduced-motion: reduce`), with `High Contrast` and all 5
  overlay toggles off by default (rendering halo-free `1 CSS px` flush boxes, trails, and
  `3.5 CSS px` cursor rings; `High Contrast` adds strictly inward `1 CSS px` dark inner box borders
  on regions `>= 4 CSS px` and `3 CSS px` dark backdrops behind trails and cursor rings) dispatched
  via `RenderTransport.sendIndicatorSettings` without cancelling active renders.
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
  `.preset-grid`), dock non-modal HUD panels into a `~45dvh` (`--mobile-sheet-height`) bottom
  peek-sheet on `<= 640px` viewports while offsetting `.status-pill` via `body.hud-panel-open`, keep
  multi-toggle grids balanced (e.g., `4x3` sampling checkboxes), centralize stacking layers and
  adaptive contrast tokens (`--color-bg-opacity: 80%`, `--color-border`, `--color-active-bg`,
  `--z-overlay`, `--z-marquee`, `--z-status`, `--z-hud` with `isolation: isolate` on `body`; use
  `hud` naming consistently with zero `chrome` identifiers) on `:root`, and place rules in their
  owning partial under `src/core_dom/styles/` following Recess property order (`css-property-order`)
  without `!important`.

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
  canvas commands and `P` while keeping `?` able to close the modal), raise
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
  colors/gradients, `:root` `--color-*` variables, `.marquee-overlay` `--marquee-*` coordinates, or
  `.julia-map-reticle` `--reticle-*` coordinates, and never put side effects inside `assert(...)`
  (`ts-no-side-effect-assert`).

## Verification

1. Fast iteration: `just check-tarski`, `just check-lint-ts`, `just check-lint-ts-ast`,
   `just check-types-ts`, and `just check-tests-ui`.
2. Final gate: `just fix` followed by `just check` (verifies Vite 8 Oxc `#private` mangling and
   `assert` stripping, `fractal-explorer-ui/tests/bundle_smoke/`, and `embed-assets`).
