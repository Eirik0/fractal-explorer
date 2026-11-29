---
name: wire-protocol-and-fractals
description: >-
  Use when adding or modifying a fractal type, render/color/thread/indicator setting, ClientMessage, WorkerMessage, ServerInit
  payload, or binary frame stream (frame_encoder.rs <-> frame.decoder.ts) across the Rust backend and TypeScript frontend.
---

# Wire Protocol, Binary Frames, and Fractal Changes

Follow these lockstep checklists whenever modifying Worker/WebSocket contracts, binary frame streaming, or fractal types so
Rust `serde` tags, `u32` frame words, TypeScript types, and Terser `_*` property mangling stay aligned.

## Adding or Modifying a JSON Wire or Worker Message

1. **Discriminant constant (`fractal-explorer-ui/src/message.types.ts`):**
   - Export the next unused numeric string constant (inspect `message.types.ts` first so discriminants never collide; never use
     a TypeScript `enum`).
2. **Unmangled contract (`fractal-explorer-ui/src/api.ts`):**
   - Define the interface with `readonly` fields and **without** trailing underscores (`src/api.ts` forbids `_` suffixes so
     Terser never mangles serialized JSON keys or `WorkerMessage` payloads).
   - **Worker-only messages** (main thread -> `client.worker.ts`, e.g., `Init`, `IndicatorSettings`, `OverlayResize`): add to
     `WorkerMessage` **only** (omit Steps 4–5).
   - **Server-bound messages** (forwarded over WebSocket): add to `ClientMessage` (included in `WorkerMessage`).
   - **Initial state handshake (`ServerInit`):** whenever adding a server-owned setting, also add it to `RenderConfig`
     (`render/config.rs`), `ServerInit` (`api.rs` `impl From<RenderConfig> for ServerInit` + `api.ts`), and the corresponding
     UI tab constructor so newly connected tabs initialize from the server's live state.
3. **Worker & UI dispatch (`fractal-explorer-ui/src/`):**
   - Normalize, clamp, and deduplicate user inputs **once** at the UI source (`Viewport`, `MouseController`, `ui.utils.ts`).
   - Handle the variant in `FractalClient.handleWorkerMessage_` (`client.worker.ts`; `typescript/switch-exhaustiveness-check`
     requires exhaustive coverage) and construct payloads with `const message: WorkerMessage = { ... };` before `postMessage`.
4. **Rust DTO & tests (`fractal_explorer/src/api.rs`):**
   - Add the matching struct-style variant (`#[serde(rename = "...")]`, plus `rename_all = "camelCase"` for multi-word fields)
     to `ClientMessage` or `ServerInit`, convert via `From`, and **add or update `serde_json` unit tests** in `api.rs`.
5. **Backend routing (`fractal_explorer/src/main.rs` & `src/render/`):**
   - Route in `handle_client_message` -> `RenderHandle` -> `Command` (coalesced while draining cancelled workers). Keep `serde`
     and wire DTOs strictly out of `render/` and other core modules, and do **not** duplicate UI clamping or settings
     deduplication on the server.

## Modifying the Binary Frame Stream (`frame_encoder.rs` <-> `frame.decoder.ts`)

1. **Server packing (`fractal_explorer/src/frame_encoder.rs` & `src/render/frame.rs`):**
   - Pack little-endian `u32` words (`[render_id, width, height, cursor_count, split_count, ...cursors, ...splits, ...pixels]`)
     converting lengths via `u32::try_from(...).expect(...)` and reading pixels via `SafeImage::pixels()`.
   - Update unit tests in `frame_encoder.rs`.
2. **Client unpacking (`fractal-explorer-ui/src/frame.decoder.ts` & `frame.decoder.test.ts`):**
   - Update `FRAME_HEADER_WORDS` / word stride constants and fail-fast `assert(...)` layout invariants in `decodeFrame`
     (`cursors_` and `splits_` are copied via `.slice(...)` when retained across frames; `pixels_` uses zero-copy
     `.subarray(...)`).
   - Update `node:test` unit tests in `frame.decoder.test.ts` (and `overlay.renderer.test.ts` if telemetry consumers change).

## Adding a New Fractal Type

1. **Scalar kernel (`fractal_explorer/src/fractals/`):**
   - Create `fractals/<name>.rs` (never `mod.rs`) with a branch-light, division-free `escape_time` loop using `CycleDetector`
     (a `Copy` struct for parameterized fractals like `Julia`—keeping fields private with `const fn new(...)` when maintaining
     invariants—or a free function for zero-parameter fractals like `Mandelbrot`).
   - Declare private `mod <name>;` in `fractals.rs` and add a struct-style variant to `Fractal` in `fractals/fractal.rs`.
2. **Bidirectional wire mapping (`fractal_explorer/src/api.rs`):**
   - Add the `#[serde(rename = "...")]` variant to `FractalDescriptor`, map **both** `impl From<FractalDescriptor> for Fractal`
     and `impl From<Fractal> for FractalDescriptor` (used by `ServerInit`), and add round-trip unit tests in `api.rs`.
3. **Frontend types & controls (`fractal-explorer-ui/src/`):**
   - Export the string discriminant in `fractal.types.ts`, widen `FractalType`, and add the variant to `FractalDescriptor` in
     `api.ts`.
   - Update `FractalTabSettings` constructor initial parameter extraction, `FRACTAL_OPTIONS`, `buildFractalParams_()`, and
     `sendFractalSettings_()` in `settings/fractal.tab.ts` (all class fields/methods outside `api.ts` must end with `_`).

## Verification

1. Run `make fix` then `make check` (which runs unit tests across Rust + UI + linters, Vite production bundling with Terser
   `_*` mangling, and `clippy`/`cargo test --features embed-assets`).
