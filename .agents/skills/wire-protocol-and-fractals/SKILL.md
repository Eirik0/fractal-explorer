---
name: wire-protocol-and-fractals
description: >-
  Use when adding or modifying a fractal type, render/color/thread setting, ClientMessage, WorkerMessage, or ServerInit payload
  across the Rust backend and TypeScript frontend.
---

# Wire Protocol and Fractal Changes

Follow these lockstep checklists whenever modifying WebSocket/Worker contracts or adding a fractal so Rust `serde` tags,
TypeScript types, and Terser `_*` property mangling stay aligned.

## Adding or Modifying a Wire or Worker Message

1. **Discriminant constant (`fractal-explorer-ui/src/message.types.ts`):**
   - Export a primitive string constant (`export const NEW_MESSAGE = "8";`). Never use a TypeScript `enum`.
2. **Unmangled contract (`fractal-explorer-ui/src/api.ts`):**
   - Define the payload interface **without** trailing underscores (`**/*api.ts` forbids `_` suffixes so Terser never mangles
     serialized keys or worker payloads) and add it to `ClientMessage`, `WorkerMessage`, or `ServerInit`.
3. **Worker & UI dispatch (`fractal-explorer-ui/src/`):**
   - Update `FractalClient.handleWorkerMessage_` in `client.worker.ts` (`typescript/switch-exhaustiveness-check` requires every
     `WorkerMessage` variant to be handled).
   - Construct payloads with an explicit `const message: WorkerMessage = { ... };` annotation before `worker.postMessage`.
4. **Rust DTO & tests (`fractal_explorer/src/api.rs`):**
   - Add the matching struct-style variant (`#[serde(rename = "...")]`, plus `rename_all = "camelCase"` for multi-word fields)
     to `ClientMessage` or `ServerInit`, convert DTOs into domain types via `From`, and **add or update `serde_json` unit
     tests** in `api.rs`.
5. **Backend routing (`fractal_explorer/src/main.rs` & `src/render/`):**
   - Route the decoded message in `handle_client_message` -> `RenderHandle` -> `Command` (coalesced during
     `Renderer::wait_for_workers()`). Keep `serde` and wire types strictly out of `render/` and other core modules.

## Adding a New Fractal Type

1. **Scalar kernel (`fractal_explorer/src/fractals/`):**
   - Create `fractals/<name>.rs` (never `mod.rs`) with a branch-light, division-free `escape_time(Point<f64>, u32) -> u32` loop
     using `CycleDetector`.
   - Declare private `mod <name>;` in `fractals.rs` and add a struct-style variant to `Fractal` in `fractals/fractal.rs`.
2. **Wire mapping (`fractal_explorer/src/api.rs`):**
   - Add the `#[serde(rename = "...")]` variant to `FractalDescriptor`, map it in `impl From<FractalDescriptor> for Fractal`,
     and add a deserialization test case in `api.rs`.
3. **Frontend types & controls (`fractal-explorer-ui/src/`):**
   - Export the string discriminant in `fractal.types.ts`, widen `FractalType`, and add the variant to `FractalDescriptor` in
     `api.ts`.
   - Update `FRACTAL_OPTIONS`, `buildFractalParams_()`, and `sendFractalSettings_()` in `settings/fractal.tab.ts` (all class
     fields and methods outside `api.ts` must end with `_`).

## Verification

1. Run `make fix` then `make check`.
2. Run `make build-server-release` followed by `make clean` to verify production Terser mangling builds cleanly and leaves no
   `fractal-explorer-ui/dist/` artifacts behind.
