---
name: wire-protocol-and-fractals
description: >-
  Use when adding or modifying a fractal type, render/color/thread/indicator setting,
  ClientMessage, WorkerMessage, ServerMessage/ServerInit payload, or binary frame stream
  (server/frame_encoder.rs <-> worker/frame.decoder.ts) across the Rust backend and TypeScript
  frontend.
---

# Wire Protocol, Binary Frames, and Fractal Changes

Follow these lockstep checklists whenever modifying Worker/WebSocket contracts, binary frame
streaming, or fractal types so Rust `serde` tags, `u32` frame words, TypeScript types, and Terser
`_*` property mangling stay aligned.

## Adding or Modifying a JSON Wire or Worker Message

1. **Discriminant constant (`fractal-explorer-ui/src/message.types.ts`):**
   - Export the next unused numeric string constant (`SERVER_INIT = "0"` is reserved for
     server-to-client `ServerInit`; inspect `message.types.ts` first so discriminants never collide;
     never use a TypeScript `enum`).
2. **Unmangled contract (`fractal-explorer-ui/src/api.ts`):**
   - Define the interface with `readonly` fields, **zero** trailing underscores, and **zero**
     runtime executable code (`project/mangling-underscore` enforces `readonly` purity in
     `src/api.ts` so Terser never mangles serialized JSON keys or `WorkerMessage` / `ServerMessage`
     payloads).
   - **Worker-only messages** (main thread -> `src/worker/client.worker.ts`, e.g., `Init`,
     `IndicatorSettings`, `OverlayResize`): add to `WorkerMessage` **only** (omit Steps 4–5).
   - **Client-to-server messages** (forwarded over WebSocket): add to `ClientMessage` (included in
     `WorkerMessage`).
   - **Server-to-client messages & handshake (`ServerMessage` / `ServerInit`):** add to
     `ServerMessage` in both `src/api.ts` and `crates/fractal_state/src/wire.rs`
     (`#[serde(tag = "type")]`), routing persistently in `src/worker/client.worker.ts` and
     `src/main.ts`. Whenever adding a server-owned setting, update `RenderConfig`
     (`crates/fractal_engine/src/render/config.rs`), `impl From<RenderConfig> for ServerMessage`,
     `ServerInit`, `settings/controller.ts`, and the matching `settings/*.settings.ts` mount
     function.
3. **Worker & UI dispatch (`fractal-explorer-ui/src/`):**
   - Normalize, clamp, and deduplicate user inputs **once** at the UI source (`Viewport`,
     `mouse.controller.ts`, `ui.utils.ts`).
   - Handle the variant in `FractalClient.handleWorkerMessage_` (`src/worker/client.worker.ts`;
     exhaustive `switch` required) and construct payloads with
     `const message: WorkerMessage = { ... };` before `postMessage`.
4. **Rust DTO, fallible validation, & tests (`crates/fractal_state/src/wire.rs`):**
   - Add the matching struct-style variant (`#[serde(rename = "...")]`, plus
     `rename_all = "camelCase"` for multi-word fields) to private `ClientMessage` or
     `pub enum ServerMessage`, map `ClientMessage` into validated `ClientCommand` via
     `TryFrom<ClientMessage>` / `parse_client_command` (enforcing untrusted WebSocket input bounds
     once at the `fractal_state/src/wire.rs` boundary: `1 <= width, height <= 16_384` with
     `<= 33_554_432` px area, `1 <= max_iterations <= MAX_ITERATIONS`, `PassMask::try_new`,
     `palette.len() <= 256` with `1 <= steps <= 4_096`, `thread_count >= 1`), and **update
     `crates/fractal_state/src/client-messages.golden.json`, `src/api.test.ts`, and
     `crates/fractal_state/src/wire.rs` unit tests** in lockstep.
5. **Backend routing & transport bounds
   (`crates/fractal_server/src/{main.rs,server/auth.rs,render/}` &
   `crates/fractal_engine/src/render/coordinator.rs`):**
   - Route validated `ClientCommand` in `ActiveSession::handle_client_command` -> `RenderHandle` ->
     `RenderCommand` -> `RenderCoordinator` (coalesced in `PendingBatch` while `Renderer` drains
     cancelled workers), keeping `serde` and wire DTOs in `fractal_state`, scheduling/coalescing in
     `fractal_engine`, and HTTP/WS glue in `fractal_server` without duplicating UI clamping or
     settings deduplication inside `fractal_engine` or `fractal_core`.
   - Preserve `WebSocketUpgrade` DoS limits (`256 KiB` `max_frame_size` and `max_message_size`,
     bounded write buffers) and `ServerAuth` (`crates/fractal_server/src/server/auth.rs`): 256-bit
     `getrandom` launch/session tokens, one-time `GET /launch?token=<hex>` -> `303` to `/` setting
     port-scoped `fractal_token_<port>` (`HttpOnly; SameSite=Strict; Path=/`), strict
     `Host == 127.0.0.1:<port>` and `Origin == http://127.0.0.1:<port>` validation (with
     `#[cfg(debug_assertions)]`-only Vite dev-proxy `Origin == http://127.0.0.1:5173` +
     `x-fractal-dev-token`), and strict HTTP security headers via `apply_security_headers`.

## Modifying the Binary Frame Stream (`server/frame_encoder.rs` <-> `worker/frame.decoder.ts`)

1. **Server packing (`crates/fractal_server/src/server/frame_encoder.rs` &
   `crates/fractal_engine/src/render/frame.rs`):**
   - Pack little-endian `u32` words in order (`render_id`, `width`, `height`, `cursor_count`,
     `split_count`, `completed_count`, `...cursors`, `...splits`, `...completed`, `...pixels`),
     converting lengths via `u32::try_from(...).expect(...)` and reading pixels via
     `SafeImage::pixels()`.
   - Update unit tests in `crates/fractal_server/src/server/frame_encoder.rs`.
2. **Client unpacking (`fractal-explorer-ui/src/worker/frame.decoder.ts` &
   `frame.decoder.test.ts`):**
   - Update `FRAME_HEADER_WORDS` / word stride constants and fail-fast `assert(...)` layout
     invariants in `decodeFrame` (`cursors_`, `splits_`, and `completed_` reuse `EMPTY_WORDS` when
     count is `0` and copy via `.slice(...)` when non-empty; `pixels_` uses zero-copy
     `.subarray(...)`).
   - Update `node:test` unit tests in `src/worker/frame.decoder.test.ts` (and
     `src/worker/overlay.renderer.test.ts` if telemetry consumers change).

## Adding a New Fractal Type

1. **Scalar & SIMD kernels (`crates/fractal_engine/src/fractals.rs` & `fractals/`):**
   - Implement `#![forbid(unsafe_code)]` scalar + scalar-FMA recurrences in `fractals/scalar.rs` (or
     `fractals/<name>.rs`, never `mod.rs`) with a flat, branch-light, division-free inner loop using
     `CycleDetector`. Poll `should_interrupt: impl FnMut() -> bool` outside a nested
     `INTERRUPT_POLL_INTERVAL` (`4_096`-step) inner chunk loop, returning `Option<u32>` (`None` on
     interrupt) so `fractals/` stays free of `render`/`atomic` dependencies and the hot inner loop
     stays register-resident.
   - Add a struct-style variant to `Fractal` in `fractals.rs` and wire
     `KernelDispatch::{eval_1, eval_4}` in `fractals/simd.rs` (`simd/{avx2_fma,neon}.rs`, keeping
     `#![forbid(unsafe_code)]` and `// cSpell:words` headers on intrinsic submodules and audited
     `#[expect(unsafe_code)]` dispatch solely in `simd.rs`).
   - Preserve interior-skipping soundness: only bivariate polynomials in `(z, c)` with `deg_z >= 2`
     and infinity bailout may use `FloodFill` / `MarianiSilver` boundary-trace skipping;
     meromorphic, non-analytic, or transcendental maps must force `Scanline`.
2. **Bidirectional wire mapping (`crates/fractal_state/src/wire.rs`):**
   - Add the `#[serde(rename = "...")]` variant to `FractalDescriptor`, map **both**
     `impl From<FractalDescriptor> for Fractal` and `impl From<Fractal> for FractalDescriptor`, and
     update `crates/fractal_state/src/client-messages.golden.json`, `src/api.test.ts`, and
     `crates/fractal_state/src/wire.rs` round-trip unit tests.
3. **Frontend types & controls (`fractal-explorer-ui/src/`):**
   - Export the string discriminant in `fractal.types.ts`, widen `FractalType`, and add the variant
     to `FractalDescriptor` in `api.ts`.
   - Update `mountFractalSettings` in `settings/fractal.settings.ts`.

## Verification

1. Run `just fix` then `just check` (runs Rust workspace + UI + linter + Python unit tests,
   `cargo doc --no-deps`, Vite Terser `_*` mangling, and `-p fractal_server` `embed-assets`), plus
   `just check-deep` when modifying fractal kernels, SIMD dispatch, or atomic/memory primitives.
