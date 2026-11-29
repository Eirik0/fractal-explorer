# AGENTS.md

## Engineering Philosophy & Non-Negotiable Principles

Act as a **Systems-Minded Numerical Graphics Engineer**. Every architectural, algorithmic, and stylistic choice in this
repository is governed by four non-negotiable engineering laws:

### 1. Performance & Mechanical Sympathy Are Paramount

- **Separate control plane from hot paths:** Escape-time loops, supersampling, pixel writes, frame encoding/decoding, and
  worker scheduling are hot paths. Perform allocations (`Vec`, `Arc`, `HashMap`, `String`), mutex locks, divisions (`1.0 / x`),
  and JSON parsing once per command, pass, or row—**never** per pixel or per sample.
- **Keep inner loops scalar, branch-light, and division-free:** Hold iteration state in local registers (`x`, `y`, `x_sq`,
  `y_sq`); reuse `x_sq` and `y_sq` across bailout checks (`x_sq + y_sq < 4.0`) and updates (`x_sq - y_sq + c.x`); compute `2xy`
  as `xy + xy`; hoist row-invariant values (`cy`) out of inner `x`/subsample loops; pre-compute reciprocals (`scale_inv`) to
  use `f64::mul_add`; and color iterations via `O(1)` slice indexing into pre-computed `Arc<Palette>` tables.
- **Preserve lock-free concurrency and work stealing:** Partition pixel buffers spatially via disjoint `SafeImageView` regions
  for lock-free parallel writes, poll `AtomicU8` `interrupt_flag` with `Ordering::Relaxed`, keep `ThreadWorker` channels
  bounded to capacity `1` so stale tasks never queue up, steal work by splitting the active worker (`can_split`) with the
  largest `AtomicU64` `samples_remaining`, and coalesce burst inputs while draining cancelled workers.
- **Maintain zero-overhead client delivery:** Pack pixels on the server as `u32::from_le_bytes([r, g, b, 255])` to match HTML5
  `ImageData` `Uint32Array` byte order directly, render off-main-thread on `OffscreenCanvas` inside a Web Worker, drop
  intermediate frames via `requestAnimationFrame` coalescing, and preserve Terser `_*` property mangling and `pure_funcs`
  assertion stripping.

### 2. Relentless Simplification & Zero Dependency Bloat

- **Zero new dependencies by default:** Do **not** add Cargo crates, npm packages, or Python libraries unless explicitly asked.
  The UI has **zero** runtime dependencies (pure Web/DOM APIs), the Python launcher uses **zero** third-party runtime libraries
  (standard library only), and the Rust backend uses a minimal crate set with explicit `tokio`/`axum` feature flags
  (`clippy::cargo` fails on duplicate transitive crate versions unless allowlisted in `.clippy.toml`).
- **Solve concrete problems, never hypothetical ones:** Do not introduce speculative traits, registries, event buses, reactive
  wrappers, or framework-like abstractions. Extract a focused module or helper only when enforcing a real boundary (such as
  `ThreadWorker<T>`, `SafeImageView`, `frame_encoder` / `frame.decoder`, `OverlayRenderer`, or DOM builders in `ui.utils.ts`).
- **Refactor toward clarity on every touch:** Flatten nested control flow (use early-return/`continue`/`break`/`let ... else`
  guard clauses for preconditions and no-ops; keep `if ... else` for post-branch cleanup invariants, immutable value
  expressions, and symmetric domain splits), shrink state surfaces, delete dead code outright, and prefer small, self-evident
  types over clever indirection.

### 3. Strict Unidirectional Layering

- **Rust wire/HTTP boundary vs. pure domain core:** Quarantine `serde` attributes, compact wire tags, HTTP asset serving, and
  binary frame packing inside `api.rs`, `assets.rs`, `frame_encoder.rs`, and `main.rs`, converting DTOs via `From`. Core
  modules (`cartesian_space`, `fractals`, `palette`, `render`, `safe_image`, `thread_worker`) must **never** depend on `api`,
  `assets`, `frame_encoder`, `axum`, or `serde`. Foundational modules (`cartesian_space`, `palette`, `safe_image`,
  `thread_worker`) must **never** depend upward on `fractals` or `render`.
- **UI separation of concerns:**
  - `index.html` defines only the static shell and semantic mount containers—never inline controls inside settings tabs.
  - `style.css` owns all layout, spacing, transitions, and `:root` `--color-*` theme variables.
  - `settings/ui.utils.ts` owns **all** `document.createElement` calls (`eslint/no-restricted-properties`) and control
    factories.
  - `viewport.ts`, `mouse.controller.ts`, `settings/controller.ts`, and `settings/*.tab.ts` own main-thread UI state, event
    listeners, and typed `WorkerMessage` dispatch.
  - `api.ts` and `*.types.ts` own wire/worker contracts; `client.worker.ts`, `frame.decoder.ts`, and `overlay.renderer.ts` own
    the `WebSocket`, binary frame decoding, and off-main-thread `OffscreenCanvas` rendering.

### 4. Invariants by Construction & Reachability-Driven Enforcement

- **Core Engineering Axiom:** If a situation **cannot** occur in real execution, do **not** write production code or synthetic
  tests to anticipate or tolerate it. If a situation **can** occur in real execution, handle it cleanly at a single boundary
  with minimal ceremony.
- **Enforce invariants at construction, fail fast internally, trust the local loopback client:** Keep struct fields private
  whenever maintaining invariants (e.g., square-pixel `CartesianSpace`, non-empty `Palette`, encapsulated `SafeImage`). Express
  internal programmer and wire-lockstep preconditions with `assert!(...)` / `.expect("lowercase reason")` /
  `unreachable!("reason")` in Rust and `assert(condition, "message")` in TypeScript (never silent `undefined` / no-op drops).
  Because the server binds strictly to `127.0.0.1` and communicates exclusively with its own embedded frontend (`serde_json`
  guarantees finite wire numbers and valid wire types):
  - Normalize, clamp, and deduplicate user events **once** at the UI source (`Viewport`, `MouseController`, `ui.utils.ts`); on
    the server, deduplicate only genuinely reachable cross-reconnect or precision-floor no-ops (`SetSize`, `Pan`, `Zoom`,
    `ResetView`).
  - Guard **only** real OS, browser, hardware, or `f64`-precision states reachable in normal local exploration (`0`-pixel
    minimized windows in `Viewport`, `thread_count` vs. `max_threads`, empty-`Palette` white fallback, fast wheel `deltaY`, and
    deep zoom-in `f64` mantissa precision exhaustion)—never speculative `.is_finite()` checks, `f64::MAX` multi-thousand-step
    zoom-out overflow, or anti-DoS upper caps.
- **Never weaken the gates:** Every style, naming, sorting, typing, mangling, layering, and spelling rule is enforced
  automatically. Never relax linter/compiler configs, add broad suppressions, or pad `.cspell.json` to excuse avoidable
  abbreviations.

---

## Fast Workflow & Verification

Always use `Makefile` targets rather than ad-hoc tool invocations (on Windows PowerShell 5.1, chain commands with
`; if ($LastExitCode -eq 0) { ... }` rather than `&&`):

- **Auto-format & auto-fix:** `make fix`
- **Full verification gate (mandatory before finishing any task):** `make check` (auto-bootstraps `npm install` + `.venv`, then
  runs spelling, formatters, Python/TS type checks, CSS/HTML/TS/Markdown/Python/Rust/TOML linters, Rust/UI/linter unit tests,
  and `check-embed`). Run `make install` to pre-install dev dependencies explicitly.
- **Targeted fast checks during iteration:**
  - Rust & Embedded Assets: `make check-format-rust`, `make check-lint-rust`, `make check-test-rs`, `make check-embed`
  - UI & Linters: `make check-format-oxfmt`, `make check-types-ts`, `make check-lint-ts`, `make check-lint-css`,
    `make check-lint-html`, `make check-test-ui`, `make check-test-linters`
  - Python / Docs / Config: `make check-types-python`, `make check-lint-python`, `make check-spelling`,
    `make check-lint-markdown` (also enforces `AGENTS.md < 22,000` bytes), `make check-lint-toml`
- **Building vs. running the app:**
  - Non-interactive builds: `make build-server-dev` (debug Rust) or `make build-server-release` (Vite bundle in
    `target/ui-dist/` + `cargo build --release --features embed-assets`; use `make check-embed` if a running release server
    locks `fractal_explorer.exe` on Windows).
  - Interactive launchers (`make run-server-dev`, `make run-server-release`) spawn servers and open a browser, blocking until
    `SIGINT`—never run them as synchronous test commands expecting exit.

### Automated Review Loop & Context Discipline

- **Mandatory fresh-context review gate (`.agents/skills/review-loop/`):** Before reporting completion or committing any
  multi-file or non-trivial code change (skipping pure Q&A and trivial 1–2 line edits), first pass `make check`, then run the
  `review-loop` skill (`run_workflow` calling `await review_loop.run_review(globals())` per `SKILL.md`). Critically verify end-
  to-end reachability on every `auto_fix` finding (discarding any suggestion that guards unreachable states or duplicates
  upstream UI guarantees), run Round 2 with `prior_fixes` after non-trivial code fixes (max 2 rounds), and present genuine
  product/UX trade-offs (`needs_decision`) to the user via `ask_question` with `(Recommended)` first.
- **Context-window protection:** Offload broad codebase exploration and post-implementation audits to `research` subagents or
  `run_workflow` so multi-file reads stay out of the main conversation. Keep `AGENTS.md` strictly below **`22,000` bytes**
  (Antigravity truncates rule files at `24,000` bytes). After committing a major phase in a multi-phase task, recommend
  `/compact` or offer a self-contained handoff prompt.

---

## Repository Architecture & Key Invariants

### Backend (`fractal_explorer/src/`)

- **`main.rs`, `assets.rs`, `api.rs`, & `frame_encoder.rs`:** Axum server on `127.0.0.1:3000` replacing any stale
  `/ws/stream_fractal` session via `active_client_id: AtomicU64` and serving embedded static assets from `assets.rs`. Sends a
  JSON `ServerInit` handshake (`From<RenderConfig>`) on socket upgrade and streams binary `u32` frames matching the client's
  `Resize` dimensions (`frame_encoder::encode_frame`: header + active worker cursors + tile split lines + RGBA pixels) while
  `Renderer` is active (plus at most one completed frame per `render_id` on idle).
- **`render/` (`config.rs`, `frame.rs`, `handle.rs`, `pass.rs`, `renderer.rs`, `task.rs` +
  `task/{flood_fill,grid,mariani_silver,sampler,scanline}.rs`) & `thread_worker.rs`:**
  - `Renderer` owns `RenderConfig`, spawns `max_threads` `ThreadWorker<RenderTask>` threads over capacity-1 `sync_channel`s,
    caps concurrent tasks at `thread_count`, publishes `FrameState` updates consumed via `RenderHandle::snapshot_frame`, and
    drains workers cleanly on `RenderHandle` `Drop` (`Message::Shutdown`).
  - `PASSES` progresses through 9 passes (`64x64`..`1x1` subsampling, then `2x2`..`16x16` supersampling). Workers check
    `interrupt_flag` (`NONE`, `SPLIT`, `CANCEL`) on every pixel/subsample and publish their cursor via
    `TaskControl::set_current_pixel` (`Ordering::Relaxed`). Any change to `PASSES`, `samples_remaining`, `ScanlineWork::split`,
    or `split_active_grid` **must** preserve sample-accounting and disjoint-bounds invariants tested across `render/`.
- **`safe_image.rs`, `cartesian_space.rs`, `fractals/`, & `palette.rs`:** `SafeImageView` splits `SafeImage` along its longer
  axis into strictly disjoint sub-rectangles. `CartesianSpace` stores `(image_size, origin, scale_inv)`, preserving square
  pixels and viewport center/area across resizes while stopping cleanly at the `f64` mantissa precision floor. `CycleDetector`
  uses intentional bitwise `f64` equality (`#[expect(clippy::float_cmp)]`). `Palette` falls back to single-color white when
  empty so modulo indexing never panics.

### Frontend (`fractal-explorer-ui/`) & Tooling (`tools/`, `.github/`)

- **Startup, worker, & overlay:** `main.ts` transfers `#fractal-canvas` and `#overlay-canvas` (`INIT`) to `client.worker.ts`,
  waits (`{ once: true }`) for `ServerInit`, then mounts `Viewport`, `MouseController`, and settings tabs. `client.worker.ts`
  owns the `WebSocket`, `#fractal-canvas` `ImageData`, and `requestAnimationFrame` loop; `frame.decoder.ts` unpacks binary
  frames; `overlay.renderer.ts` draws DPI-scaled dual-stroke split lines and cursor rings on `#overlay-canvas`.
- **Protocol lockstep (`.agents/skills/wire-protocol-and-fractals/`):** Keep JSON wire discriminants (`api.ts`, `*.types.ts`
  <-> `api.rs`) and binary frame words (`frame.decoder.ts` <-> `frame_encoder.rs`) + unit tests in lockstep. Worker-only
  `WorkerMessage` variants stay on `WorkerMessage`; WebSocket messages belong to `ClientMessage`.
- **Tooling & CI:** `tools/linters/` implements zero-build native `.ts` `oxlint` (`project/*`) and `html-validate`
  (`strict-html/*`) plugins (see `.agents/skills/custom-linter-rules/`). `tools/launcher/` supervises `dev`/`release`
  processes. Keep `.github/workflows/ci.yaml` `determine-which-jobs` `pathspec`s aligned when adding config or test files.

---

## Strict Coding & Style Standards

### All Files

- **Formatting & line width:** Maximum **127 characters** per line everywhere; run `make fix` for formatting.
- **Spelling (`.cspell.json`):** Use complete words (`removeButton`, `incomingImageBuffer`). Never add abbreviations or typos
  to `.cspell.json`; scope genuine technical terms under `languageSettings` and wrap word lists in
  `/* cSpell:disable */ ... /* cSpell:enable */`.
- **Comments:** Explain only non-obvious math or invariants. Never restate signatures, narrate obvious code or test assertions,
  add `# Panics` on obvious `assert!`, or reference previous/historical behavior.

### Rust (`fractal_explorer/`)

- **Modules & idioms:** Rust 2024 (`cargo +nightly fmt`). **Never create `mod.rs` files** (`clippy::mod_module_files`)—place
  `foo.rs` alongside `foo/bar.rs`, keep child `mod` items private, and re-export minimal facades via `pub use`. Use
  `let`-chains, **struct-style enum variants (`Variant { field: Type }`)** (never tuple variants), `const fn` on pure
  constructors/getters, and alphabetical `#[derive(Clone, Copy, Debug, Eq, PartialEq)]`.
- **Strict lints & safety (`Cargo.toml`):** `unsafe_code = "forbid"`, plus `clippy::all`, `pedantic`, `nursery`, and `cargo`
  under `-D warnings`.
  - Widen numbers via `From` (`f64::from(x)`—never `as`); reserve `as` strictly for bounded narrowing paired with a narrow
    `#[expect(clippy::cast_possible_truncation, ...)]` (`clippy::allow_attributes` denies `#[allow]`), and prefer `div_ceil`,
    `try_from`, `saturating_*`, or `wrapping_*`.
  - Never call `.unwrap()`, `dbg!`, `todo!`, or `unimplemented!`—propagate errors or use `.expect("lowercase invariant")`, and
    bind intentionally ignored results with `let _ = ...`.

### TypeScript, HTML, & CSS (`fractal-explorer-ui/`, `tools/linters/`)

- **Terser property mangling & `src/api.ts` boundary (CRITICAL RELEASE INVARIANT):**
  - `vite.config.ts` mangles **every property ending in `_`** (`regex: /_$/`), enforced by `project/mangling-underscore`:
  - **Wire/Worker interfaces MUST live in `src/api.ts`** (`**/api.ts`, `**/*.api.ts`), where `readonly` fields are used and
    trailing underscores are **forbidden** so WebSocket JSON keys and `WorkerMessage` payloads are never mangled.
  - **Everywhere else in UI production code (`fractal-explorer-ui/src/**/*.ts` excluding `api.ts` and `*.test.ts`):** Every
    class/type property, method, and accessor **must** end with `_` (`worker_`, `state_`, `sendColorSettings_()`). Return
    tuples (`[number, number, number]`) from internal helpers and forbid `static` class members (define constants at module
    scope).
- **Module, type, & `assert` rules (`.oxlintrc.json`, `tsconfig.base.json`):**
  - Only `.ts` files (`project/no-js-files`), explicit `.ts` extensions on all relative imports (`import/extensions`), inline
    `type` specifiers (`import { type WorkerMessage } from "./api.ts"`), and erasable TypeScript syntax (`erasableSyntaxOnly`:
    zero `enum`s via `project/no-ts-enum`, `namespace`s, or constructor parameter properties—use string constants in
    `*.types.ts` and explicit class fields).
  - **Never put side effects inside `assert(...)`** (`project/no-side-effect-assert`): Terser `pure_funcs: ["assert"]` strips
    the entire call in production builds; bind to a `const` variable first. In `*.test.ts`, use `node:assert/strict` and prefix
    `node:test` calls with `void describe(...)` / `void it(...)`.
  - Use explicit `public`/`private` + `readonly` modifiers, explicit `: void`/return types, exhaustive `switch` statements,
    `undefined` instead of `null`, bracket access on index signatures (`button.dataset["tabTarget"]`), arrow listener
    properties (`private readonly handleWheel_ = (event: WheelEvent): void => { ... };`), explicit
    `const message: WorkerMessage = ...` before `postMessage`, and zero `console.*` calls.
  - Naming (`project/identifier-case`, `unicorn/filename-case`): `kebab-case` filenames, `strictCamelCase` variables/functions
    (`_`-prefixed unused parameters), `PascalCase` types/classes, and `UPPER_CASE` top-level primitive `const`s.
- **HTML & CSS (`.htmlvalidate.json`, `.stylelintrc.json`):** `kebab-case` IDs/classes, explicit `type="button"` on `<button>`,
  `<main>` landmark (`strict-html/require-main`), no inline `<script>`/`<style>`/`on*` (`strict-html/no-inline-script`), and
  **`strict-html/attr-sorted` order**: `class`, `id`, `name`, `src`, `for`, `type`, `rel`, `href`, `value`, `title`, `alt`,
  `role`, then ASCII-alphabetical (`aria-*`, `data-*`). Follow `stylelint-config-recess-order` and only touch `.style` in TS
  for dynamic user colors/gradients or `:root` custom properties.

### Python, TOML, & Markdown

- **Python (`.ruff.toml`, `pyrightconfig.json`, `.agents/pyrightconfig.json`):** Python 3.11+ standard-library-only,
  `basedpyright` `strict`, docstrings on public items (`D`), full type annotations (`ANN`), `logging`/`sys.stdout.write` over
  `print()` (`T20`), and `pathlib` over `os.path` (`PTH`).
- **TOML & Markdown (`.tombi.toml`, `.rumdl.toml`):** Schema-validated TOML (`tombi`); single `#` heading (`MD041`), explicit
  language tags on fenced code blocks (`MD040`), and `<= 127` characters per line (`MD013`).
