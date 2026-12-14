---
name: ui-architecture-and-ux
description: >-
  Use when editing frontend DOM layout, CSS styling, settings tabs, canvas controls, keyboard/mouse
  interaction, or accessibility under fractal-explorer-ui/.
---

# UI Architecture, Layout Stability, & UX

Follow these conventions for `fractal-explorer-ui/` so controls stay visually stable, accessible,
cleanly owned, and isolated under TypeScript 7, ES2022 `#private`, and `WebWorker` `lib` boundaries.

## 5-Tab Client vs. Server Ownership

Keep client-only preferences strictly off the WebSocket wire protocol and server render lifecycle:

- **General** (`settings/general.ts`): client-only Panel Theme (opacity, background, foreground CSS
  vars) and Display (HiDPI toggle via `Viewport`).
- **Fractal** (`settings/fractal.ts`): server-owned fractal selector and dynamic per-fractal
  parameters (`ClientMessage::FractalSettings`).
- **Render** (`settings/render.ts`): server-owned Render Strategy, Max Iterations, Threads, and
  12-pass Sampling ladder (`4x3` checkbox grid).
- **Overlay** (`settings/overlay.ts`): client-only Render, Split, and Completion indicators
  dispatched via `WORKER_INDICATOR_SETTINGS` to `src/worker/client.ts` without cancelling active
  renders.
- **Colors** (`settings/color.ts`): server-owned palette stops, gradient bar, and logarithmic step
  sliders.

## Layout Stability & Visual Hierarchy

- **Prevent control drift under repeated clicks:** Anchor action buttons (`Add Color`,
  `Remove Color`) **above** variable-size or wrapping containers (such as the swatch list), and keep
  variable-height fractal parameters isolated on the `Fractal` tab so switching fractals or adding
  stops never shifts sibling buttons under the pointer.
- **3:1 spacing hierarchy:** Group every multi-row setting inside `.setting-control` (`5px`
  intra-setting gap) inside a `<fieldset class="settings-group"><legend>...</legend></fieldset>`
  (`14px` inter-setting gap via `.settings-group` / `.settings-group-body`). Never add ad-hoc inner
  borders or per-setting margin hacks to distinguish controls.
- **Symmetrical grids, `--z-*` tokens, & clean CSS sections:** Keep multi-toggle grids balanced
  (e.g., `4x3` sampling checkboxes), centralize stacking layers on `:root` (`--z-overlay`,
  `--z-chrome` with `isolation: isolate` on `body`), and place rules in their owning section of
  `src/style.css` following `stylelint-config-recess-order` without `!important`.

## Module Boundaries, `#private` Classes, & Teardown

- **DOM builder vs. math separation (`settings/controls_dom.ts`, `*_dom.ts`, &
  `settings/control_math.ts`):** `*_dom.ts` modules own **all** `document.createElement` /
  `createElementNS` calls (`eslint/no-restricted-properties`), while pure numerical/bitmask helpers
  live in `settings/control_math.ts` and color math (`rgbToHex`/`hexToRgb` returning named
  `RgbColor`) lives in `settings/color.ts`. Validate `<select>` membership with `options.find(...)`
  rather than unchecked `as` casts.
- **Single-instance `mount*` / `initialize*` functions, ES2022 `#private`, & `AbortController`:**
  Prefer plain functions (`mountGeneralSettings`, `mountFractalSettings`, `mountRenderSettings`,
  `mountOverlaySettings`, `initializeMouseController`, `initializeKeyboardController`). When a class
  manages stateful lifecycle (`Viewport`, `ColorSettings`, `ColorStop`, `OverlayRenderer`,
  `FractalClient`), use native ES2022 `#private` fields/methods with all `PropertyDefinition`s above
  `constructor()` in `readonly`-first order (`project/class-encapsulation`) and register event
  listeners with `{ signal }` on an `AbortController` for deterministic `dispose()` teardown.
- **Worker & Canvas 2D isolation:** Keep `WebSocket`, binary frame decoding
  (`worker/frame_decoder.ts`), and `OffscreenCanvas` drawing (`worker/client.ts`,
  `worker/overlay_renderer.ts`) inside `src/worker/` under `tsconfig.worker.json`
  (`"lib": ["WebWorker", "ESNext"]`, zero `document` or `window` globals), isolating boundary casts
  strictly to `worker/worker_transport.ts`.

## Accessibility, User-Preference Media Queries, & Strict CSP

- **Controls, keyboard hygiene, & media queries:** Set explicit `type="button"` on non-submit
  buttons, `aria-label` on icon-only and swatch buttons, theme-reactive `:focus-visible` outlines
  via `var(--color-fg)`, ignore canvas keyboard shortcuts whenever an `INPUT`, `SELECT`, or
  `TEXTAREA` is focused, and honor `prefers-reduced-motion`, `prefers-reduced-transparency`
  (overriding `--color-bg: var(--color-bg-base)` and `backdrop-filter: none`), and `forced-colors`
  in `src/style.css`.
- **Strict CSP & sink isolation:** The server enforces `Content-Security-Policy`
  (`default-src 'self'`, `script-src 'self' 'wasm-unsafe-eval'`, `worker-src 'self'`,
  `style-src 'self'`), `X-Content-Type-Options: nosniff`, and `Referrer-Policy: no-referrer`. Inline
  `<style>`, HTML `style="..."` attributes, `setAttribute("style", ...)`, `style.cssText`, and
  untrusted dynamic URL sinks (`project/safe-url-sink`) are forbidden; only use CSP-safe CSSOM
  `.style` mutations (`style.setProperty`, `style.backgroundColor`, `style.background`) for dynamic
  user colors/gradients or `:root` `--color-*` variables, and never put side effects inside
  `assert(...)` (`project/no-side-effect-assert`).

## Verification

1. Fast iteration: `just check-lint-css`, `just check-lint-html`, `just check-lint-ts`,
   `just check-types-ts`, and `just check-tests-ui`.
2. Final gate: `just fix` followed by `just check` (verifies Vite `ecma: 2022` `#private`
   minification, `bundle_smoke_test.ts`, and `embed-assets`).
