# Project Review Rubric Overlay (`fractal-explorer`)

Declarative domain-specific checks merged into `review-loop` tactical lenses via
`[review].overlay_path` in `project.toml`.

## simplification-architecture

- **Domain companion views & RFC-1857 drop order:** Preserve `RenderConfig`, `FrameSnapshot`,
  `TaskContext`, `TaskControl`, `SafeImage` / `SafeImageView` / `DirtyTileBatch` borrow-splitting
  views, `Option<Product>` `ViewportState`, `RenderHandle` / `mount*Settings` facades, and
  destruction order across `InstanceLockGuard`, `ThreadWorker`, and `Renderer` (`workers` declared
  before `receiver`).
- **Entry boundaries & crate DAG:** Enforce `fractal_core` <- `fractal_engine` <- `fractal_state` <-
  `fractal_server`, single-boundary wire parsing in `crates/fractal_state/src/wire.rs`
  (`ClientCommand` `TryFrom` + `PassMask::try_new`), `256 KiB` `WebSocketUpgrade` caps,
  `crates/fractal_server/src/server/auth.rs` `Host`/`Origin`/cookie validation, and audited
  `#[expect(unsafe_code)]` confined strictly to `crates/fractal_engine/src/fractals/simd.rs`.

## idioms-tests-docs

- **Host encapsulation, property suites, & cross-boundary naming:** Keep `fractal_server`
  `[[bin]]`-only (confining ephemeral `127.0.0.1:0` loopback and temp-dir tests to
  `crates/fractal_server`), maintain bounded `proptest` / `fast-check` / `Hypothesis` property and
  stateful-trace oracles (`< 2.0 s` debug `just check`, deeper sweeps under
  `--release --features deep-tests`), audit `.cargo/mutants.toml` exclusions strictly to principled
  non-behavioral cases, and verify Rust/TypeScript wire and frame parity
  (`encode_frame`/`decodeFrame`, `max_iterations`/`maxIterations`, `pass_mask`/`passMask`,
  `render_id`/`renderId`, `cursors`, `splits`, `completed`) across `wire.rs`, `render/config.rs`,
  `*_api.ts`, `worker_transport.ts`, and `fractal-explorer-ui/src/core_dom/settings/*.ts`.

## systems-concurrency-math

- **Escape-time & progressive-render hot paths:** Audit `fractals/simd.rs`, `fractals/scalar.rs`,
  `supersample`, border-trace loops, `DirtyTileBatch` pixel writes, `PackedCellGrid` 2-bit packing,
  `RenderWork::split` (`area > 1`), `YieldBudget` / `StepOutcome::Yield`,
  `RenderPass::samples_remaining`, `server/frame_encoder.rs` <-> `core_worker/frame_decoder.ts` word
  strides and `EMPTY_WORDS` reuse, single state ownership across `main.rs` / `RenderHandle` /
  `Renderer` / `RenderCoordinator` / `FrameState` / `SafeImage` / `Viewport` / `AppStateStore` /
  `server/client.ts`, `CartesianSpace` square-pixel, upward `+Im(c)`, resize, translate, and `f64`
  ULP-floor math, and require Tier-3 diff-scoped `just check-mutants` before handoff when
  non-trivial numerical, concurrency, kernel, or wire-validation logic changes under `crates/`.

## ui-layout-css-a11y

- **5-tab fractal settings drawer:** Keep the `General`, `Fractal`, `Render`, `Overlay`, and
  `Colors` tabs layout-stable when adding/removing palette stops or switching Mandelbrot/Julia
  parameters, keeping client-only theme/overlay toggles out of `fractal_state` wire messages and
  isolating `fractal-explorer-ui/src/core_worker/` and `fractal-explorer-ui/src/server/client.ts`
  from DOM globals.

## linters-agentic-meta

- **UI vs. config/test scoping:** Keep `.oxlintrc.json` DOM restrictions
  (`eslint/no-restricted-properties`) scoped to `fractal-explorer-ui/**/*` (exempting `*_dom.ts` for
  `createElement*` and UI tests), `eslint/no-restricted-globals` (`document`, `window`) scoped to
  `fractal-explorer-ui/src/core_worker/**/*.ts` and `fractal-explorer-ui/src/server/client.ts`, and
  native `tarski_core` TS AST rules (`ts-identifier-case` object keys on `*.config.*`,
  `ts-pure-api-contract` `"contract"` on `*_api.ts` and `"consumer"` on other non-test/non-config
  modules) free of project-specific paths.
