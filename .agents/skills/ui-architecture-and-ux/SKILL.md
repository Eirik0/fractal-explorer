---
name: ui-architecture-and-ux
description: >-
  Use when editing frontend DOM layout, CSS styling, settings tabs, canvas controls, keyboard/mouse
  interaction, or accessibility under fractal-explorer-ui/.
---

# UI Architecture, Layout Stability, & UX

Follow these conventions for `fractal-explorer-ui/` so controls stay visually stable, accessible,
cleanly owned, and safe under Vite + Terser `_*` property mangling.

## 5-Tab Client vs. Server Ownership

Keep client-only preferences strictly off the WebSocket wire protocol and server render lifecycle:

- **General** (`settings/general.settings.ts`): client-only Panel Theme (opacity, background,
  foreground CSS vars) and Display (HiDPI toggle via `Viewport`).
- **Fractal** (`settings/fractal.settings.ts`): server-owned fractal selector and dynamic
  per-fractal parameters.
- **Render** (`settings/render.settings.ts`): server-owned Render Strategy, Max Iterations, Threads,
  and 12-pass Sampling ladder (`4x3` checkbox grid).
- **Overlay** (`settings/overlay.settings.ts`): client-only Render, Split, and Completion indicators
  dispatched to `src/worker/client.worker.ts` without cancelling active renders.
- **Colors** (`settings/color.settings.ts`): server-owned palette stops, gradient bar, and
  logarithmic step sliders.

## Layout Stability & Visual Hierarchy

- **Prevent control drift under repeated clicks:** Anchor action buttons (`Add Color`,
  `Remove Color`) **above** variable-size or wrapping containers (such as the swatch list), and keep
  variable-height fractal parameters isolated on the `Fractal` tab so switching fractals or adding
  stops never shifts sibling buttons under the pointer.
- **3:1 spacing hierarchy:** Group every multi-row setting inside `.setting-control` (`5px`
  intra-setting gap) inside a `<fieldset class="settings-group"><legend>...</legend></fieldset>`
  (`14px` inter-setting gap via `.settings-group` / `.settings-group-body`). Never add ad-hoc inner
  borders or per-setting margin hacks to distinguish controls.
- **Symmetrical grids & clean CSS sections:** Keep multi-toggle grids balanced (e.g., `4x3` sampling
  checkboxes) and place rules in their owning stylesheet section of `src/style.css` following
  `stylelint-config-recess-order`.

## Module Boundaries & Controller Patterns

- **DOM builder purity (`settings/ui.utils.ts` & `*.dom.ts`):** `settings/ui.utils.ts` and
  component-scoped `*.dom.ts` modules own **all** `document.createElement` / `createElementNS` calls
  (`eslint/no-restricted-properties`), containing **only** reusable or component-scoped DOM
  builders. Never place domain helpers (e.g., `rgbToHex`/`hexToRgb` belong in `color.settings.ts`)
  or tab/controller state (belongs in `controller.ts`) inside `ui.utils.ts` or `*.dom.ts`.
- **Single-instance `mount*` / `initialize*` functions:** Prefer plain functions
  (`mountGeneralSettings`, `mountFractalSettings`, `mountRenderSettings`, `mountOverlaySettings`,
  `initializeMouseController`, `initializeKeyboardController`). Use a private class wrapped in
  `mount*` only when managing real mutable instance state (e.g., `ColorSettings` in
  `color.settings.ts`).
- **Worker & Canvas 2D separation:** Keep `WebSocket`, binary frame decoding
  (`worker/frame.decoder.ts`), and `OffscreenCanvas` drawing (`worker/client.worker.ts`,
  `worker/overlay.renderer.ts`) inside `src/worker/` (zero `document` or `window` globals). Use
  native CSS color strings directly for Canvas 2D styles rather than parsed color wrappers.

## Accessibility, Theme Reactivity, & Release Safety

- **Controls & keyboard hygiene:** Set explicit `type="button"` on non-submit buttons, `aria-label`
  on icon-only and swatch buttons, theme-reactive `:focus-visible` outlines via `var(--color-fg)`,
  and ignore canvas keyboard shortcuts whenever an `INPUT`, `SELECT`, or `TEXTAREA` element is
  focused.
- **Strict CSP & minimal CSSOM `.style` mutations:** The server enforces `Content-Security-Policy`
  (`default-src 'self'`, `script-src 'self' 'wasm-unsafe-eval'`, `worker-src 'self'`,
  `style-src 'self'`), `X-Content-Type-Options: nosniff`, and `Referrer-Policy: no-referrer`. Inline
  `<style>`, HTML `style="..."` attributes, and `setAttribute("style", ...)` /
  `setAttributeNS(..., "style", ...)` are forbidden (`strict-html/no-inline-script`,
  `html-validate`, `project/no-inline-style-attribute`); only use CSP-safe CSSOM `.style` mutations
  (`style.setProperty`, `style.backgroundColor`, `style.background`) for dynamic user
  colors/gradients or `:root` `--color-*` variables, keeping all layout and visibility (`.hidden`)
  in `style.css`.
- **Terser `_*` mangling & `assert`:** Keep wire/worker interfaces in `src/api.ts` (`readonly`, zero
  trailing `_`, zero runtime statements), end all other UI properties/methods in `_`, construct
  `const message: WorkerMessage = ...` before `postMessage`, and never put side effects inside
  `assert(...)`.

## Verification

1. Fast iteration: `just check-lint-css`, `just check-lint-html`, `just check-lint-ts`,
   `just check-types-ts`, and `just check-tests-ui`.
2. Final gate: `just fix` followed by `just check` (verifies production Vite + Terser mangling and
   `embed-assets`).
