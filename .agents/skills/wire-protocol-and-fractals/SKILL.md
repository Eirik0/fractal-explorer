---
name: wire-protocol-and-fractals
description: >-
  Use when adding or modifying a fractal type, render/color/thread/indicator setting,
  ClientMessage, WorkerMessage, ServerMessage/ServerInit payload, or binary frame stream
  (fractal_state/src/frame_codec.rs <-> core_worker/{frame_decoder,frame_presenter}.ts) across the
  Rust backend and TypeScript frontend.
---

# Wire Protocol, Binary Frames, and Fractal Changes

Follow these lockstep checklists whenever modifying Worker/WebSocket contracts, binary frame
streaming, or fractal types so Rust `serde` DTOs, `tarski emit-contracts` `*_api.ts` contracts,
integer-tagged (`0..4`) `worker_api.ts` envelopes, `AppStateSnapshot` reconciliation, and `u32`
frame words stay aligned.

## Adding or Modifying a JSON Wire or Worker Message

1. **Pure `*_api.ts` contracts (`core_protocol/protocol_api.ts`, `core_protocol/transport_api.ts`,
   `core_worker/frame_api.ts`, `core_worker/worker_api.ts`):**
   - **Generated Rust <-> TS contracts (`src/core_protocol/protocol_api.ts`,
     `src/core_worker/frame_api.ts`, `src/web/runtime/wasm_abi_api.ts`):** Never hand-edit generated
     `*_api.ts` files (`linguist-generated=true`). Define `#[serde]` DTOs and `pub const` bounds in
     `crates/fractal_core/src/{cartesian_space,safe_image}.rs`,
     `crates/fractal_engine/src/render/{config,pass}.rs`,
     `crates/fractal_state/src/{wire,frame_codec}.rs`, or `crates/fractal_wasm/src/abi.rs` (or
     project scalar `project.toml` keys via `manifest_constants`, such as `[wasm]` memory/stack
     sizes) in `project.toml` `[[contracts]]` and run `just fix-contracts` (or `just fix`);
     `tarski check` enforces zero-drift parity, and `ts-pure-api-contract` (`"contract"` mode)
     enforces `100%` runtime-free deep-`readonly` types and primitive-literal `UPPER_CASE`
     constants.
   - **Wasm FFI entrypoint alignment:** Export Rust Wasm FFI entrypoints with
     `#[unsafe(export_name = "strictCamelCase")]` and type callable `WebAssembly.Instance.exports`
     or transport interfaces (`RenderTransport`, Wasm bridges) in non-`*_api.ts` transport modules
     while keeping pure data/constant definitions in `*_api.ts`.
   - **Worker-only messages (`src/core_worker/worker_api.ts`):** Tag main-to-worker envelopes with
     compact integer discriminants (`0..3`: `WORKER_INIT = 0`, `WORKER_OVERLAY_RESIZE = 1`,
     `WORKER_INDICATOR_SETTINGS = 2`, `WORKER_CLIENT_MESSAGE = 3` wrapping
     `{ readonly command: ClientMessage }` sequenced single-owner inside `WorkerCommandGate` in
     `core_worker/compositor/command_gate.ts` via `PresentationPipeline`; and shared worker-to-main
     `WORKER_RENDER_STATUS = 4` carrying state-change-throttled `RenderStatusSnapshot` payloads
     (orthogonal `RenderProgressState` union `"empty"` / `"restarting"` / `"progress"` + optional
     `ViewportTelemetry`) tracked by `WorkerRenderStatusTracker` in
     `core_worker/render_status_tracker.ts` (consuming shared `FrameStatusHeader` from
     `core_worker/frame_decoder.ts`) and narrowed via `isWorkerRenderStatus` in
     `core_worker/worker_transport.ts`; never use a TypeScript `enum`), keeping `OffscreenCanvas`
     transfer types strictly out of pure `ESNext` `core_protocol/`. For worker-only messages, add to
     `src/core_worker/worker_api.ts` (and `core_protocol/transport_api.ts` + `render_transport.ts`
     if dispatched by `core_dom/`) **only** (omit Steps 3–4).
   - **Client-to-server & server-to-client messages (`ClientEnvelope` / `ClientMessage` /
     `ServerMessage`):** Add the struct variant (`#[serde(rename = "...")]`, plus
     `rename_all = "camelCase"` for multi-word fields; `ClientEnvelope { seq, command }` carries the
     monotonic sequence number once on the outer envelope) in `crates/fractal_state/src/wire.rs`
     (`SERVER_INIT = "0"` is reserved for `ServerInit`, which also carries
     `presets: Vec<PresetDescriptor>` from `crates/fractal_state/src/presets.rs`), regenerate
     `src/core_protocol/protocol_api.ts`, and route server settings through `RenderConfig`
     (`crates/fractal_engine/src/render/config.rs`, with `MIN_ITERATIONS = 1`,
     `MAX_ITERATIONS = 10_000_000`, `DEFAULT_MAX_ITERATIONS = 100_000`),
     `impl From<RenderConfig> for ServerMessage`, `ServerInit`, `core_protocol/app_state*.ts`, and
     `core_dom/settings/*.ts`.
2. **Worker & UI dispatch (`fractal-explorer-ui/src/`):**
   - Normalize, clamp, and deduplicate user inputs **once** at the UI source (`Viewport`,
     `core_dom/input/{gesture_math,pointer_controller,keyboard_controller}.ts`,
     `core_dom/settings/control_math.ts`, `core_dom/settings/controls_dom.ts`); pointer, wheel,
     marquee, `Ctrl+Drag`, and keyboard navigation emit atomic `CLIENT_TRANSFORM_VIEW`
     (`pan?: { dx, dy }` quantized to exact integer backing pixels with remainder carry,
     `anchored?: { anchorX, anchorY, logScale?, deltaRotation? }`, forwarded with zero main-thread
     `rAF` hop into `WorkerCommandGate` which dispatches the leading-edge spatial transform
     immediately from idle, preserves pure integer pans as `CLIENT_TRANSFORM_VIEW`, and emits
     zoom/rotate as `CLIENT_SET_VIEW`) or `CLIENT_RESET_VIEW` commands (plus resize-invariant
     `CLIENT_SET_VIEW` with `(centerX, centerY, span, rotation)`, where `CartesianSpace::set_view`
     clamps out-of-envelope `scale_inv` into `[min_scale, max_scale]` for representable centers and
     ignores non-finite/non-positive inputs or unrepresentable centers `max_scale < min_scale`),
     while settings views mutate `AppStateStore` (`"local"` commits) and
     `bindTransportSync(store, transport)` in `core_protocol/app_state.ts` dispatches changed
     wire/indicator payloads and suppresses echoes on `"server"` (`applyServerInit`) commits.
   - In `src/server/main.ts`, wrap `Worker` via `createWorkerRenderTransport(worker)` from
     `src/core_worker/worker_render_transport.ts` (or bind `const message: WorkerMessage = { ... };`
     before `postMessage`, enforced by `ts-pure-api-contract` `"consumer"` mode). Keep zero-cost
     `MessageEvent<unknown>` and `JSON.parse` boundary narrowing isolated strictly inside
     `src/core_worker/worker_transport.ts`.
   - Handle `WorkerMessage` variants exhaustively in `FractalClientSession`
     (`src/server/workers/client.ts`) **and** `WebPresenterSession.handleMessage`
     (`src/web/workers/presenter.ts`).
3. **Rust DTO, fallible validation, & golden parity (`crates/fractal_state/src/wire.rs`):**
   - Map private `ClientEnvelope { seq, command: ClientMessage }` into validated
     `SequencedClientCommand { seq, command: ClientCommand }` via `TryFrom` and
     `parse_client_command` (enforcing untrusted WebSocket input bounds once at the `wire.rs`
     boundary: `1 <= width, height <= MAX_IMAGE_DIMENSION` with `<= MAX_IMAGE_PIXELS` area, finite
     `SetView` `span >= f64::MIN_POSITIVE`, `1 <= max_iterations <= MAX_ITERATIONS`,
     `PassMask::try_new`, `palette.len() <= MAX_PALETTE_STOPS` with `1 <= steps <= MAX_COLOR_STEPS`,
     `NonZeroU32::new(thread_count)`), and **update
     `crates/fractal_state/src/{client-messages,server-messages,cartesian-space}.golden.json`,
     `src/core_protocol/protocol_api_test.ts`, `src/core_worker/compositor/viewport_pose_test.ts`,
     and `crates/fractal_state/src/wire_test.rs` unit tests** in lockstep.
4. **Backend routing & transport bounds
   (`crates/fractal_server/src/{main.rs,server/auth.rs,render/}` &
   `crates/fractal_engine/src/render/coordinator.rs`):**
   - Route validated `SequencedClientCommand` in `ActiveSession::handle_client_command`
     (`crates/fractal_server/src/server/session.rs`) -> `RenderHandle::apply_client_command` ->
     `RenderCommand` -> `RenderCoordinator` (`coordinator/{command,scheduler}.rs`, carrying
     transient `acknowledged_seq` on `PendingBatch` into single-owner `FrameState`, or calling
     `FrameState::acknowledge_seq` on spatial/config no-ops, and signaling
     `tokio::sync::Notify::notify_waiters`), keeping `serde` and wire/frame codecs in
     `fractal_state`, scheduling/coalescing in `fractal_engine` (`RenderConfig` storing `NonZeroU32`
     thread counts), and HTTP/WS glue (bounded `1`-slot `render_id` preemption `FrameAckGate` backed
     by `tokio::sync::watch` paired with bounded `<= 2` pre-epoch fast-ACK holding and
     `"arm-if-idle"` gesture barriers in `server/workers/client.ts`) in `fractal_server`.
   - Preserve `WebSocketUpgrade` DoS limits (`256 KiB` `max_frame_size` and `max_message_size`,
     bounded write buffers), explicit
     `CloseFrame(WEBSOCKET_CLOSE_SUPERSEDED, "Superseded by another tab")` preemption in
     `crates/fractal_server/src/main.rs` (`stream_fractal` / `handle_incoming_messages` /
     `send_frames` via `WEBSOCKET_CLOSE_SUPERSEDED` emitted from `wire.rs` `[[contracts]]`, draining
     `&mut receiver` up to `WEBSOCKET_CLOSE_HANDSHAKE_TIMEOUT` (`200 ms`) until client `Close` echo
     or EOF so unread client commands never trigger TCP `RST` that wipes `CloseFrame(4000)`),
     visibility/focus-gated reconnect with `seq: 0` cached `CLIENT_RESIZE` replay in
     `src/server/{connection_controller,main}.ts` and `src/server/workers/{client,client_api}.ts`
     (using integer `10..12` worker-local control tags disjoint from Rust string `ServerMessage`
     tags), and `ServerAuth` (`crates/fractal_server/src/server/auth.rs`): 256-bit `getrandom`
     launch/session tokens, one-time `GET /launch?token=<hex>` -> `303` to `/` setting port-scoped
     `fractal_token_<port>` (`HttpOnly; SameSite=Strict; Path=/`), strict `Host == 127.0.0.1:<port>`
     and `Origin == http://127.0.0.1:<port>` validation (with `#[cfg(debug_assertions)]`-only Vite
     dev-proxy `Origin == http://127.0.0.1:5173` + `x-fractal-dev-token`), and strict HTTP
     security + COOP/COEP/CORP headers via `apply_security_headers`.
5. **Dual-host `fractal_wasm` & `src/web/` invariants (`crates/fractal_wasm/src/` &
   `fractal-explorer-ui/src/web/`):**
   - Route every validated `SequencedClientCommand` identically through `fractal_wasm::WasmRuntime`
     via the shared-memory `WasmCommandRing` (`src/web/runtime/wasm_memory.ts` <->
     `command_ring.rs`, `64 x 16 KiB` UTF-8 JSON slots + `doorbell` `Atomics.notify`), keeping
     `crates/fractal_wasm` dependency-free and `ClientCommand::into_render_command` shared via
     `fractal_state`.
   - Maintain the 3-role flat worker pool in threaded mode (non-blocking `rAF` Presenter Worker in
     `src/web/workers/presenter.ts` + blocking futex Coordinator Worker `runCoordinatorLoop` in
     `coordinator.ts` + lazy high-water Compute Workers `runWorkerLoop` in `compute.ts`, booting
     with `initialThreadCount` (`3/4 * maxThreads`) slabs/workers and spawning delta slots via
     `WEB_SPAWN_COMPUTE_WORKERS` when `CLIENT_THREAD_SETTINGS` exceeds the current high-water mark,
     paired with ascending lowest-slot `0..thread_count - 1` allocation in `RenderCoordinator`;
     spawned flat from `src/web/main.ts` via static `.js` worker assets for `worker-src 'self'`,
     never using `blob:` URLs or `worker.terminate()`), initializing `__stack_pointer` and
     `__wasm_init_tls` **before** any Rust `extern "C"` call (`initSecondaryWorkerTls`) and cleanly
     shutting down via `requestShutdown()` on `pagehide`.
   - Maintain the 1-worker single-threaded cooperative fallback (`wasm-single` via
     `stepCooperativeSlice` + `ackCooperativeFrame` under `StepOutcome::Yield`) when cross-origin
     isolation is unavailable (`Shift+Reload`, Private Browsing, restricted WebViews), with
     `Viewport` pixel governing (`governedMaxPixels(maxPages)` down the
     `2 GiB -> 1 GiB -> 512 MiB -> 256 MiB` ladder), `LinearMemoryViews` refreshing typed arrays
     after `memory.grow`, `WasmFrameSlot` (`src/web/runtime/wasm_frame_slot.ts`) driving direct
     zero-staging `FramePresenter.applyStridedFrame` dirty-tile blits
     (`FRAME_SLOT_READY -> FRAME_SLOT_READING -> FRAME_SLOT_EMPTY`, reusing `decodeFrameHeader` from
     `core_worker/frame_decoder.ts` and rolling back unread slot publishes via
     `drain_before_reallocate -> FrameState::rollback_last_publish`) paired with uncapped reusable
     `Vec<AtomicU32>` telemetry slices exposed via `FRAME_SLOT_HEADER_WORDS` (`32`) dynamic byte
     offsets (`FRAME_SLOT_{WORKERS,SPLITS,COMPLETED}_BYTE_OFFSET_WORD`), and Vite-emitted root
     `./sw.js` (`src/web/workers/sw.ts`).

## Modifying the Binary Frame Stream (`frame_codec.rs` <-> `frame_decoder.ts`)

1. **Server packing, dirty tiles, & word-stride constants (`crates/fractal_core/src/safe_image.rs`,
   `crates/fractal_state/src/frame_codec.rs`, & `crates/fractal_engine/src/render/frame.rs`):**
   - Keep `DIRTY_TILE_SIZE` (`64`) in `fractal_core::safe_image` and `FRAME_HEADER_WORDS` (`27`),
     `FRAME_POSE_OFFSET_WORDS` (`12`, 8-byte-aligned byte offset `48`),
     `FRAME_PASS_PROGRESS_OFFSET_WORDS` (`20`, byte offset `80`), `PASS_PROGRESS_WORDS` (`4`),
     `FRAME_SURFACE_EPOCH_WORD` (`24`), `FRAME_PAN_X_WORD` (`25`), `FRAME_PAN_Y_WORD` (`26`),
     `ACTIVE_WORKER_WORDS` (`8`), `OVERLAY_RECT_WORDS` (`5`), `NO_CURSOR_COORD` (`4_294_967_295`),
     `TILE_HEADER_WORDS` (`4`), `TILE_STEP_SHIFT` (`29`), `TILE_WIDTH_MASK` (`536_870_911`), and
     `FRAME_ACK_WORDS` (`1`) as `pub const` in `fractal_state::frame_codec` (emitted to
     `src/core_worker/frame_api.ts`), packing `(pass_index << 16) | worker_id` via
     `pack_worker_pass`, `(step_code << 29) | width` via `pack_tile_width_step` (geometric
     `log2(step)` code `0..=6` -> `1..=64`, code `7` reserved), and the shared 27-word header via
     `encode_frame_header_words` across both `encode_frame` and `SharedFrameSlot::publish`.
   - Pack the 108-byte little-endian header (`frame_seq`, `render_id`, `acknowledged_seq`,
     `pass_index`, `completed_passes`, `enabled_passes`, `width`, `height`, `worker_count`,
     `split_count`, `completed_count`, `tile_count` followed by `f64[4]`
     `[center_x, center_y, scale_inv, rotation]`, `u32[4]` packed 13-pass sample-coverage bytes with
     the 3 trailing unused padding bytes in word 3 guaranteed zero at compile time, and
     `(surface_epoch, pan_x, pan_y)` surface-shift coordinates computed off the pixel hot path in
     single-pass `FrameCursor::poll` holding strictly the render's initial coarse pass
     (`FrameState::is_in_coarse_first_pass` on `passes.first_pass()`, never streaming partial
     initial coarse tiles or stalling subsequent stages) across `ValidRects`-scheduled two-tier
     stages), variable uncapped overlay telemetry (`...workers`, `...splits`, `...completed`), and
     2D-merged same-step `64x64` `DirtyTile`s (`[x, y, packed_width_step, height]` +
     `ceil(w/step) * ceil(h/step)` row-major RGBA `u32` words whose `<= 1 KiB` bitmask and `~2 KiB`
     `AtomicU8` `tile_steps` are drained under `Mutex<SharedFrameState>` via
     `FrameCursor::poll_with_wake` + `FrameWakeLatch` and whose pixels are streamed lock-free
     outside the mutex in a single pass via `SafeImage::append_rect_strided_le_bytes`) using
     `encode_frame`, paired with 4-byte binary `FrameAck` (`encode_frame_ack` / `decode_frame_ack`).
   - Update `crates/fractal_state/src/binary-frames.golden.json` and unit tests in
     `crates/fractal_state/src/frame_codec_test.rs` (plus `.github/ci.toml` `check-tests-ui` `paths`
     if golden fixture paths change).
2. **Client unpacking & `rAF` dirty-rect presentation
   (`fractal-explorer-ui/src/core_worker/{frame_decoder,frame_presenter,presentation_pipeline}.ts`):**
   - Import word-stride and tile-step constants from `./frame_api.ts` and preserve fail-fast
     `assert(...)` layout, non-zero `surfaceEpoch`, zero trailing `passProgress` padding bytes,
     valid geometric `log2(step)` code (`0..=6`, rejecting `7`), and tile-bounds invariants in
     shared `decodeFrameHeader`, `decodeFrame`, `unpackTileWidth`, and `unpackTileStep` (`workers`,
     `splits`, and `completed` reuse `EMPTY_WORDS` when count is `0` and copy via `.slice(...)` when
     non-empty; each dirty tile's `pixels` uses zero-copy `.subarray(...)`), paired with
     `encodeFrameAck(frameSeq)`.
   - Keep `FramePresenter` (`src/core_worker/frame_presenter.ts`) as a thin 2-surface `0 ms` live
     dark-matte compositor (`#base` shifting in lockstep with `(surfaceEpoch, panX, panY)` via
     `shiftSlotByPanDelta`, lazy `alpha = 0` `#incoming` allocated only on new-epoch zoom/rotate/
     resize/transition renders and released on promotion, clearing the display only when the
     reprojected surface does not cover the viewport under `imageSmoothingEnabled = false` with zero
     pose-hold FPS caps) backed by `TileSurfaceUploader` (`<= 960 KiB` 64-row native strips and lazy
     `<= 480 KiB` coarse scratch `OffscreenCanvas`, zero full-resolution CPU `ImageData` shadow
     buffer) and coordinated via `PresentationPipeline` (`core_worker/presentation_pipeline.ts`)
     across both `src/server/workers/client.ts` and `src/web/workers/presenter.ts`, acknowledging
     discarded stale-size frames so `FrameAckGate` never deadlocks and keeping
     `if (!(event.data instanceof ArrayBuffer)) { throw new TypeError(...); }` in
     `src/server/workers/client.ts`.
   - Update `node:test` unit tests in `src/core_worker/frame_decoder_test.ts` (verifying
     `binary-frames.golden.json` bit-for-bit), `src/core_worker/frame_presenter_test/`, and
     `src/core_worker/overlay/renderer_test.ts` if telemetry consumers change.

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
     `src/core_protocol/protocol_api.ts`, and update
     `crates/fractal_state/src/client-messages.golden.json`,
     `crates/fractal_state/src/server-messages.golden.json`,
     `src/core_protocol/protocol_api_test.ts`, and `crates/fractal_state/src/wire_test.rs`
     round-trip unit tests.
3. **Frontend state, presets, & controls (`crates/fractal_state/src/presets.rs`,
   `src/core_protocol/app_state.ts`, & `src/core_dom/`):**
   - Import the generated `FRACTAL_*` discriminant from `core_protocol/protocol_api.ts` and update
     `AppStateStore` (`app_state.ts`, including exhaustive `setFractal`),
     `core_protocol/explorer_commands.ts` (`FRACTAL_FAMILY_LABELS`), `mountFractalSettings`
     (`core_dom/settings/fractal.ts`), and `core_dom/hud/preset_gallery_dom.ts` (`FILTER_OPTIONS`
     and exhaustive `resolvePresetThumbnailUrl`). The Diagnostics panel's `Scale` readout in
     `core_dom/hud/render_status_format.ts` and `DiagnosticsPanelDom` requires zero per-fractal
     frontend wiring because it formats the geometric complex-plane span directly from
     `ViewportTelemetry` / `ViewportPose.scaleInv`.
   - Keep `crates/fractal_state/src/presets.rs` strictly geometric (`const PRESETS: &[Preset]` with
     compile-time `snake_case` ID, uniqueness, finiteness, and `span >= f64::MIN_POSITIVE` checks,
     paired with 4K `CartesianSpace::from_view` parity tests in `presets_test.rs`) and regenerate
     static `16x` RGB PNGs via
     `cargo run --release --locked -p fractal_state --example generate_assets`, verified end-to-end
     in `fractal-explorer-ui/tests/bundle_smoke/static_assets_test.ts`.

## Verification

1. Run `just fix` then `just check` (verifies `tarski emit-contracts` parity across
   `protocol_api.ts`, `frame_api.ts`, and `wasm_abi_api.ts`, Rust workspace, `tarski`, UI, and
   Python unit tests, `wasm32` Clippy, `cargo doc --no-deps`, Vite 8 Oxc `#private` minification and
   `assert` stripping across both `src/server/` and `src/web/`, and `-p fractal_server`
   `embed-assets`), plus `just check-deep` (Miri + release oracles + dual-mode `.wasm` symbol
   audits) and `just build-page-release` / `just page` / `just page-dev` when changing Wasm or
   browser PWA host flows.
