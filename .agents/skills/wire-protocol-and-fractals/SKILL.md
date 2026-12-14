---
name: wire-protocol-and-fractals
description: >-
  Use when adding or modifying a fractal type, render/color/thread/indicator setting,
  ClientMessage, WorkerMessage, ServerMessage/ServerInit payload, or binary frame stream
  (server/frame_encoder.rs <-> worker/frame_decoder.ts) across the Rust backend and TypeScript
  frontend.
---

# Wire Protocol, Binary Frames, and Fractal Changes

Follow these lockstep checklists whenever modifying Worker/WebSocket contracts, binary frame
streaming, or fractal types so Rust `serde` DTOs, `repo_lint emit-contracts` `*_api.ts` contracts,
integer-tagged (`0..3`) `WorkerMessage` envelopes, and `u32` frame words stay aligned.

## Adding or Modifying a JSON Wire or Worker Message

1. **Pure `*_api.ts` contracts (`protocol_api.ts`, `worker/frame_api.ts`, `worker/worker_api.ts`):**
   - **Generated Rust <-> TS contracts (`src/protocol_api.ts`, `src/worker/frame_api.ts`):** Never
     hand-edit generated `*_api.ts` files (`linguist-generated=true`). Define `#[serde]` DTOs and
     `pub const` bounds in `crates/fractal_state/src/wire.rs` (listed in `project.toml`
     `[[contracts]]`) and run `just fix-contracts` (or `just fix`); `repo_lint check` enforces
     zero-drift parity, and `project/pure-api-contract` (`"contract"` mode) enforces `100%`
     runtime-free deep-`readonly` types and primitive-literal `UPPER_CASE` constants.
   - **Worker-only messages (`src/worker/worker_api.ts`):** Tag main-to-worker envelopes with
     compact integer discriminants (`0..3`: `WORKER_INIT = 0`, `WORKER_OVERLAY_RESIZE = 1`,
     `WORKER_INDICATOR_SETTINGS = 2`, `WORKER_CLIENT_MESSAGE = 3` wrapping
     `{ readonly payload: ClientMessage }`; never use a TypeScript `enum`). For worker-only
     messages, add to `WorkerMessage` in `src/worker/worker_api.ts` **only** (omit Steps 3–4).
   - **Client-to-server & server-to-client messages (`ClientMessage` / `ServerMessage`):** Add the
     struct variant (`#[serde(rename = "...")]`, plus `rename_all = "camelCase"` for multi-word
     fields) in `crates/fractal_state/src/wire.rs` (`SERVER_INIT = "0"` is reserved for
     `ServerInit`), regenerate `src/protocol_api.ts`, and route server settings through
     `RenderConfig` (`crates/fractal_engine/src/render/config.rs`),
     `impl From<RenderConfig> for ServerMessage`, `ServerInit`, `settings/controller.ts`, and
     `settings/*.ts`.
2. **Worker & UI dispatch (`fractal-explorer-ui/src/`):**
   - Normalize, clamp, and deduplicate user inputs **once** at the UI source (`Viewport`,
     `mouse_controller.ts`, `settings/control_math.ts`, `settings/controls_dom.ts`).
   - Send `ClientMessage` payloads via `postClientMessage(worker, payload)` from
     `src/worker/worker_transport.ts` (or bind `const message: WorkerMessage = { ... };` before
     `postMessage`, enforced by `project/pure-api-contract` `"consumer"` mode). Keep zero-cost
     `MessageEvent<unknown>` and `JSON.parse` boundary narrowing isolated strictly inside
     `src/worker/worker_transport.ts`.
   - Handle `WorkerMessage` variants exhaustively in `FractalClient.#handleWorkerMessage`
     (`src/worker/client.ts`).
3. **Rust DTO, fallible validation, & golden parity (`crates/fractal_state/src/wire.rs`):**
   - Map private `ClientMessage` into validated `ClientCommand` via `TryFrom<ClientMessage>` /
     `parse_client_command` (enforcing untrusted WebSocket input bounds once at the `wire.rs`
     boundary: `1 <= width, height <= MAX_IMAGE_DIMENSION` with `<= MAX_IMAGE_PIXELS` area,
     `1 <= max_iterations <= MAX_ITERATIONS`, `PassMask::try_new`,
     `palette.len() <= MAX_PALETTE_STOPS` with `1 <= steps <= MAX_COLOR_STEPS`,
     `NonZeroU32::new(thread_count)`), and **update
     `crates/fractal_state/src/client-messages.golden.json`,
     `crates/fractal_state/src/server-messages.golden.json`, `src/protocol_api_test.ts`, and
     `crates/fractal_state/src/wire_test.rs` unit tests** in lockstep.
4. **Backend routing & transport bounds
   (`crates/fractal_server/src/{main.rs,server/auth.rs,render/}` &
   `crates/fractal_engine/src/render/coordinator.rs`):**
   - Route validated `ClientCommand` in `ActiveSession::handle_client_command`
     (`crates/fractal_server/src/server/session.rs`) -> `RenderHandle` -> `RenderCommand` ->
     `RenderCoordinator` (coalesced in `PendingBatch` while `Renderer` drains cancelled workers),
     keeping `serde` and wire DTOs in `fractal_state`, scheduling/coalescing in `fractal_engine`
     (`RenderConfig` storing `NonZeroU32` thread counts), and HTTP/WS glue in `fractal_server`.
   - Preserve `WebSocketUpgrade` DoS limits (`256 KiB` `max_frame_size` and `max_message_size`,
     bounded write buffers) and `ServerAuth` (`crates/fractal_server/src/server/auth.rs`): 256-bit
     `getrandom` launch/session tokens, one-time `GET /launch?token=<hex>` -> `303` to `/` setting
     port-scoped `fractal_token_<port>` (`HttpOnly; SameSite=Strict; Path=/`), strict
     `Host == 127.0.0.1:<port>` and `Origin == http://127.0.0.1:<port>` validation (with
     `#[cfg(debug_assertions)]`-only Vite dev-proxy `Origin == http://127.0.0.1:5173` +
     `x-fractal-dev-token`), and strict HTTP security headers via `apply_security_headers`.

## Modifying the Binary Frame Stream (`server/frame_encoder.rs` <-> `worker/frame_decoder.ts`)

1. **Server packing & word-stride constants (`crates/fractal_state/src/wire.rs`,
   `crates/fractal_server/src/server/frame_encoder.rs`, &
   `crates/fractal_engine/src/render/frame.rs`):**
   - Keep `FRAME_HEADER_WORDS`, `CURSOR_WORDS`, `SPLIT_WORDS`, and `COMPLETED_WORDS` as `pub const`
     in `fractal_state::wire` (emitted to `src/worker/frame_api.ts`).
   - Pack little-endian `u32` words in order (`render_id`, `width`, `height`, `cursor_count`,
     `split_count`, `completed_count`, `...cursors`, `...splits`, `...completed`, `...pixels`),
     converting lengths via `u32::try_from(...).expect(...)` and reading pixels via
     `SafeImage::pixels()`.
   - Update unit tests in `crates/fractal_server/src/server/frame_encoder_test.rs`.
2. **Client unpacking (`fractal-explorer-ui/src/worker/frame_decoder.ts` &
   `frame_decoder_test.ts`):**
   - Import word-stride constants from `./frame_api.ts` and preserve fail-fast `assert(...)` layout
     invariants in `decodeFrame` (`cursors`, `splits`, and `completed` reuse `EMPTY_WORDS` when
     count is `0` and copy via `.slice(...)` when non-empty; `pixels` uses zero-copy
     `.subarray(...)`), keeping
     `if (!(event.data instanceof ArrayBuffer)) { throw new TypeError(...); }` in
     `worker/client.ts`.
   - Update `node:test` unit tests in `src/worker/frame_decoder_test.ts` (and
     `src/worker/overlay_renderer_test.ts` if telemetry consumers change).

## Adding a New Fractal Type

1. **Scalar & SIMD kernels (`crates/fractal_engine/src/fractals.rs` & `fractals/`):**
   - Implement `#![forbid(unsafe_code)]` scalar + scalar-FMA recurrences in `fractals/scalar.rs` (or
     `fractals/<name>.rs`, never `mod.rs`) with a flat, branch-light, division-free inner loop using
     `CycleDetector`. Poll `should_interrupt: impl FnMut() -> bool` outside a nested
     `INTERRUPT_POLL_INTERVAL` (`4_096`-step) inner chunk loop, returning `Option<u32>` (`None` on
     interrupt) so `fractals/` stays free of `render`/`atomic` dependencies and the hot inner loop
     stays register-resident.
   - Add a struct-style variant to `Fractal` in `fractals/model.rs` and wire
     `KernelDispatch::{eval_1, eval_4}` in `fractals/simd.rs` (`simd/{avx2_fma,neon}.rs`, keeping
     `#![forbid(unsafe_code)]` and `// cSpell:words` headers on intrinsic submodules and audited
     `#[expect(unsafe_code)]` dispatch solely in `simd.rs`).
   - Preserve interior-skipping soundness: only bivariate polynomials in `(z, c)` with `deg_z >= 2`
     and infinity bailout may use `FloodFill` / `MarianiSilver` boundary-trace skipping;
     meromorphic, non-analytic, or transcendental maps must force `Scanline`.
2. **Bidirectional wire mapping & generated contracts (`crates/fractal_state/src/wire.rs`):**
   - Add the `#[serde(rename = "...")]` variant to `FractalDescriptor`, map **both**
     `impl From<FractalDescriptor> for Fractal` and `impl From<Fractal> for FractalDescriptor`, run
     `just fix-contracts` to regenerate `FRACTAL_*` constants and `FractalDescriptor` in
     `src/protocol_api.ts`, and update `crates/fractal_state/src/client-messages.golden.json`,
     `crates/fractal_state/src/server-messages.golden.json`, `src/protocol_api_test.ts`, and
     `crates/fractal_state/src/wire_test.rs` round-trip unit tests.
3. **Frontend controls (`fractal-explorer-ui/src/settings/fractal.ts`):**
   - Import the generated `FRACTAL_*` discriminant from `../protocol_api.ts` and update
     `mountFractalSettings` and `buildFractalDescriptor` in `settings/fractal.ts`.

## Verification

1. Run `just fix` then `just check` (verifies `repo_lint emit-contracts` parity, Rust workspace, UI,
   linter, and Python unit tests, `wasm32` Clippy, `cargo doc --no-deps`, Vite `ecma: 2022`
   `#private` minification, and `-p fractal_server` `embed-assets`), plus `just check-deep` when
   modifying fractal kernels, SIMD dispatch, or atomic/memory primitives.
