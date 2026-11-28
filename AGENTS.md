# AGENTS.md

## Engineering Philosophy & Non-Negotiable Principles

Act as a **Systems-Minded Numerical Graphics Engineer**. Every architectural, algorithmic, and stylistic choice in this
repository is governed by four non-negotiable engineering laws:

### 1. Performance & Mechanical Sympathy Are Paramount

- **Separate control plane from hot paths:** Escape-time loops, supersampling, pixel writes, frame streaming, and worker
  scheduling are hot paths. Perform allocations (`Vec`, `Arc`, `HashMap`, `String`), mutex locks, divisions (`1.0 / x`), and
  JSON parsing once per command, pass, or row—**never** per pixel or per sample.
- **Keep inner loops scalar, branch-light, and division-free:** Hold iteration state in local registers (`x`, `y`, `x_sq`,
  `y_sq`); reuse `x_sq` and `y_sq` across bailout checks (`x_sq + y_sq < 4.0`) and updates (`x_sq - y_sq + c.x`); compute `2xy`
  as `xy + xy`; hoist row-invariant values (`cy`) out of inner `x`/subsample loops; pre-compute reciprocals (`scale_inv`) to
  use `f64::mul_add`; and color iterations via `O(1)` slice indexing into pre-computed `Arc<Palette>` tables.
- **Preserve lock-free concurrency and work stealing:** Partition pixel buffers spatially via disjoint `SafeImageView` regions
  for lock-free parallel writes, poll `AtomicU8` `interrupt_flag` with `Ordering::Relaxed`, keep `ThreadWorker` channels
  bounded to capacity `1` so stale tasks never queue up, steal work by splitting the active worker with the largest `AtomicU64`
  `samples_remaining`, and coalesce burst inputs in `wait_for_workers()` after cancelling in-flight tasks.
- **Maintain zero-overhead client delivery:** Pack pixels on the server as `u32::from_le_bytes([r, g, b, 255])` to match HTML5
  `ImageData` `Uint32Array` byte order directly, render off-main-thread on `OffscreenCanvas` inside a Web Worker, drop
  intermediate frames via `requestAnimationFrame` coalescing, and preserve compile-time constant inlining, Terser `_*` property
  mangling, and `pure_funcs` assertion stripping.

### 2. Relentless Simplification & Zero Dependency Bloat

- **Zero new dependencies by default:** Do **not** add Cargo crates, npm packages, or Python libraries unless explicitly asked.
  The UI has **zero** runtime dependencies (pure Web/DOM APIs), the Python launcher uses **zero** third-party runtime libraries
  (standard library only), and the Rust backend uses a minimal crate set with explicit `tokio`/`axum` feature flags
  (`clippy::cargo` fails on duplicate transitive crate versions unless allowlisted in `.clippy.toml`).
- **Solve concrete problems, never hypothetical ones:** Do not introduce speculative traits, registries, event buses, reactive
  wrappers, or framework-like abstractions. Extract a generic primitive or helper only when enforcing a real boundary (such as
  `ThreadWorker<T>`, `SafeImageView`, or DOM builders in `ui.utils.ts`).
- **Refactor toward clarity on every touch:** Flatten nested control flow, shrink state surfaces, delete dead code outright
  (never comment it out or silence it with `#[allow(dead_code)]`), and prefer small, self-evident types over clever
  indirection.

### 3. Strict Unidirectional Layering

- **Rust wire boundary vs. pure domain core:** Quarantine `serde` attributes, compact wire tags, and DTO structs strictly
  inside `api.rs`, converting into domain types via `From`. Core modules (`cartesian_space`, `fractals`, `palette`, `render`,
  `safe_image`, `thread_worker`) must **never** depend on `api`, `axum`, or `serde`. Foundational modules (`cartesian_space`,
  `palette`, `safe_image`, `thread_worker`) must **never** depend upward on `fractals` or `render`.
- **UI separation of concerns:**
  - `index.html` defines only the static shell and semantic mount containers—never inline controls inside settings tabs.
  - `style.css` owns all layout, spacing, transitions, and `:root` `--color-*` theme variables.
  - `ui.utils.ts` owns **all** `document.createElement` calls and reusable control/row factories.
  - `*controller.ts` and `*.tab.ts` own UI state, event listeners, and typed `WorkerMessage` dispatch.
  - `api.ts` and `*.types.ts` own wire/worker contracts; `client.worker.ts` owns the `WebSocket` and `OffscreenCanvas`.

### 4. Invariants by Construction & Total Automated Enforcement

- **Enforce invariants at construction, fail fast internally, trust the local loopback client:** Keep struct fields private
  whenever maintaining invariants (e.g., aspect-normalized `CartesianSpace`, clamped non-empty `Palette`). Express internal
  programmer preconditions with `assert!(...)` / `.expect("lowercase reason")` / `unreachable!("reason")` in Rust and
  `assert(condition, "message")` in TypeScript. Because the server binds strictly to `127.0.0.1` and communicates exclusively
  with its own embedded frontend (`serde_json` already guarantees finite numbers and valid wire types), do **not** clutter
  handlers or domain types with speculative `.is_finite()` checks or artificial upper caps; guard **only** real OS, browser, or
  hardware states reachable in normal local use (`0`-pixel minimized windows, `thread_count` vs. `max_threads`, `Palette`
  step/empty invariants, and fast mouse-wheel `deltaY`).
- **Never weaken the gates:** Every style, naming, sorting, typing, mangling, and spelling rule is enforced by config files.
  Never relax linter/compiler configs, add broad suppressions, or pad `.cspell.json` to excuse avoidable abbreviations.

---

## Fast Workflow & Verification

Always use `Makefile` targets rather than ad-hoc tool invocations (on Windows PowerShell 5.1, chain commands with
`; if ($LastExitCode -eq 0) { ... }` rather than `&&`):

- **Auto-format & auto-fix:** `make fix` (`oxfmt`, `ruff`, `cargo +nightly fmt`, `tombi`, `stylelint`, `oxlint`, `rumdl`, and
  `cargo clippy --fix --all-targets`).
- **Full verification gate (mandatory before finishing any task):** `make check` (auto-bootstraps `npm install` + `.venv`
  tooling as needed, then runs `cspell`, all formatters, `basedpyright`, `tsc`, `stylelint`, `html-validate`, `oxlint`,
  `rumdl`, `ruff`, `cargo clippy --all-targets -- -D warnings`, `tombi lint`, `cargo test`, and `node --test`). Run
  `make install` to pre-install dev dependencies explicitly.
- **Targeted fast checks during iteration:**
  - Rust: `make check-format-rust`, `make check-lint-rust`, `make check-test-rs`
  - UI & Linters: `make check-format-oxfmt`, `make check-types-ts`, `make check-lint-ts`, `make check-lint-css`,
    `make check-lint-html`, `make check-test-ui`, `make check-test-linters`
  - Python / Docs / Config: `make check-types-python`, `make check-lint-python`, `make check-spelling`,
    `make check-lint-markdown`, `make check-lint-toml`
- **Building vs. running the app:**
  - Non-interactive build verification: `make build-server-dev` (pure Rust) or `make build-server-release` (Vite build into
    `target/ui-dist/` followed by `cargo build --release --features embed-assets`). Default Cargo builds omit `rust-embed`, so
    pure-Rust checks never depend on Node.js or embed stale UI assets.
  - Interactive launchers (`make run-server-dev`, `make run-server-release`) spawn server processes and open a browser window,
    blocking until `SIGINT`—never run them as synchronous test commands expecting exit.

### Automated Review Loop & Context Discipline

- **Mandatory fresh-context review gate (`.agents/skills/review-loop/`):** Before reporting completion or committing any
  multi-file or non-trivial code change (skipping pure Q&A and trivial 1–2 line edits), first pass `make check`, then run the
  `review-loop` skill (`run_workflow` invoking `review_loop.run_review(globals())` per `SKILL.md`). Auto-apply unambiguous
  `auto_fix` bugs, races, dead code, comment bloat, and visibility cleanups (up to 2 rounds), and present genuine design/UX
  trade-offs (`needs_decision`) to the user via `ask_question` with `(Recommended)` first.
- **Context-window protection:** Offload broad codebase exploration and post-implementation audits to `research` subagents or
  `run_workflow` so multi-file reads stay out of the main conversation. Keep `AGENTS.md` strictly below **`22,000` bytes**
  (Antigravity truncates rule files at `24,000` bytes). After committing a major phase in a multi-phase task, recommend
  `/compact` or offer a self-contained handoff prompt so the next phase starts in a clean context.

---

## Repository Architecture & Key Invariants

### Backend (`fractal_explorer/src/`)

- **`main.rs`, `assets.rs`, `api.rs`, & `frame_encoder.rs`:** Axum server on `127.0.0.1:3000` replacing any stale
  `/ws/stream_fractal` session via `active_client_id: AtomicU64` and serving embedded static assets from `assets.rs`. Queries
  `available_parallelism()` (capped at `128`), sends a JSON `ServerInit` handshake converted from `RenderConfig` on socket
  upgrade, and streams `u32` binary frames (`frame_encoder::encode_frame`: header + active worker cursors + tile split lines +
  RGBA pixels) while `Renderer` is active (plus one final frame on idle) while handling compact JSON `ClientMessage`s.
- **`render/` (`config.rs`, `frame.rs`, `handle.rs`, `renderer.rs`, `task.rs`, `work.rs`, `pass.rs`) & `thread_worker.rs`:**
  - `Renderer` owns `RenderConfig` (defaulting `thread_count` to `3/4` of `max_threads`), spawns `max_threads`
    `ThreadWorker<RenderTask>` threads over capacity-1 `sync_channel`s, caps active concurrent tasks at `thread_count`, and
    publishes encapsulated `FrameState` snapshots (`FrameSnapshot`: active `TaskControl` cursors and `SplitLine`s) to
    `RenderHandle`.
  - `PASSES` progresses through 9 passes: `64x64`, `16x16`, `4x4`, `2x2`, and `1x1` subsampling, followed by `2x2`, `4x4`,
    `8x8`, and `16x16` supersampling.
  - Workers check `interrupt_flag` (`NONE`, `SPLIT`, `CANCEL`) on every pixel and supersample iteration and publish their
    current global pixel via `TaskControl::set_current_pixel` (`Ordering::Relaxed`). On `Split` or `Complete`, `Renderer`
    schedules `SPLIT` on unsplit active workers with the highest `samples_remaining` while
    `active_tasks.len() + splits_in_flight < thread_count`. On `Render`/`Pause`, `Renderer` sends `CANCEL` to all active
    workers and folds queued messages in `wait_for_workers()` before starting a fresh render.
  - Any modification to `PASSES`, `RenderPass::samples_remaining`, or `RenderWork::split` **must** preserve sample-accounting
    and disjoint-bounds invariants verified by unit tests in `pass.rs` and `work.rs`.
- **`safe_image.rs`:** `SafeImage` owns `Box<[AtomicU32]>`; `SafeImageView` holds `Arc<SafeImage>` and splits along the longer
  axis (`is_landscape()`) into strictly disjoint sub-rectangles for safe, lock-free concurrent writes (`set_pixel`,
  `fill_rect`) and streaming reads (`Ordering::Relaxed`).
- **`cartesian_space.rs` & `fractals/`:** `CartesianSpace` expands initial/reset bounds (`normalize()`) to preserve square
  pixels, preserves viewport center and area across window resizes (`set_image_size()`), and caches `scale_inv`.
  `CycleDetector` runs Brent's power-of-two tortoise/hare check with intentional bitwise `f64` equality
  (`#[allow(clippy::float_cmp)]`—false negatives only cost extra iterations, whereas epsilon-based false positives corrupt
  fractal boundaries).
- **`palette.rs`:** Pre-computes cyclic `Rgb` lookup vectors wrapped in `Arc<Palette>`, clamping per-stop steps to
  `MAX_STEPS_PER_COLOR` (`100_000`) with `saturating_add` and falling back to single-color white when empty or zero-stepped so
  modulo indexing in `get_color` can never panic.

### Frontend (`fractal-explorer-ui/`)

- **Two-step startup & main thread (`main.ts`, `viewport.ts`, `mouse.controller.ts`, `settings/`):** Transfers
  `#fractal-canvas` and `#overlay-canvas` via `transferControlToOffscreen()` (`INIT`) to `client.worker.ts`, waits
  (`{ once: true }`) for `ServerInit` confirming the WebSocket is open, then initializes `Viewport` (managing HiDPI
  `devicePixelRatio` scaling and `RESIZE` / `OVERLAY_RESIZE` dispatch), `MouseController` (Pointer Events with pointer capture
  and normalized wheel zoom), `GeneralTabSettings`, `FractalTabSettings`, and `ColorTabSettings`.
- **Worker & overlay (`client.worker.ts`, `frame.decoder.ts`, `overlay.renderer.ts`):** `client.worker.ts` owns the `WebSocket`
  (`binaryType = "arraybuffer"`), `#fractal-canvas` `ImageData`, and `requestAnimationFrame` scheduling; `frame.decoder.ts`
  unpacks `u32` binary frames (tested via `make check-test-ui`); `overlay.renderer.ts` renders batched two-pass dual-stroke
  split lines and cursor circles on `#overlay-canvas` at native DPI.
- **Wire protocol lockstep (`api.ts`, `message.types.ts`, `fractal.types.ts` <-> `api.rs`):** Discriminants use compact numeric
  strings (`"0"`, `"1"`, ...). Update TypeScript types, Rust `#[serde(...)]` attributes, and `api.rs` unit tests in lockstep
  (see `.agents/skills/wire-protocol-and-fractals/`).

### Tooling & CI (`tools/`, `.github/`)

- **`tools/linters/`:** Zero-build TypeScript project (`tsconfig.json`, `NodeNext`, `noEmit: true`, `erasableSyntaxOnly: true`)
  loaded directly as native `.ts` plugins on Node `>=22.18` / `26 LTS`. Implements custom `oxlint` AST rules (`project/*`,
  scoped in `.oxlintrc.json` to `fractal-explorer-ui/**` and `*.config.*` so linters never self-host) and `html-validate` rules
  (`strict-html/*`), tested via `node:test` (`make check-test-linters`; see `.agents/skills/custom-linter-rules/`).
- **`tools/launcher/`:** Standard-library-only Python 3.11+ supervisors (`dev.py`, `release.py`) managing server/Vite lifecycle
  and browser launch.
- **`.github/`:** GitHub Actions CI (`workflows/ci.yaml` + `actions/check-dependencies-changed/action.yaml`) staging format,
  lint, typecheck, OS-matrix tests, and embedded release builds; keep job `pathspec`s aligned when adding new config files.

---

## Strict Coding & Style Standards

### All Files

- **Line width & formatting (`.editorconfig`, `.oxfmtrc.json`):** Maximum **127 characters** per line everywhere, UTF-8, `LF`
  endings, final newline, and 2-space indent (`Makefile` uses tabs). Run `make fix` to apply formatting automatically.
- **Spelling (`.cspell.json`):** All identifiers, comments, configs, and docs are spell-checked. Use complete words
  (`removeButton`, `incomingImageBuffer`). Never add abbreviations or typos to `.cspell.json`; scope genuine technical terms
  under `languageSettings` when possible and wrap custom `"words"` lists in `/* cSpell:disable */ ... /* cSpell:enable */`.
- **Comments:** Keep comments sparse and high-signal—explain only non-obvious math or invariants. Never restate signatures,
  narrate obvious code or test assertions, or reference previous/historical behavior.

### Rust (`fractal_explorer/`)

- **Edition, modules, & imports (`.rustfmt.toml`):** Rust 2024 (`edition = "2024"`, `resolver = "3"`), formatted with
  `cargo +nightly fmt`. Use `let`-chains to flatten nested conditionals. **Never create `mod.rs` files**—place `foo.rs`
  alongside `foo/bar.rs`, keep child `mod` items private, re-export minimal facades via `pub use`, and group imports into
  `std`, external crates, and `self`/`super`/`crate`.
- **Idiom & type conventions:** Use **struct-style enum variants (`Variant { field: Type }`)**, never tuple variants. Mark pure
  constructors/getters/geometry helpers `const fn`. Derive traits alphabetically
  (`#[derive(Clone, Copy, Debug, Eq, PartialEq)]`) and document public items and invariants with `///`
  (`missing_copy_implementations`, `missing_debug_implementations`, and `missing_docs` are active).
- **Strict lints & safety (`Cargo.toml`):** `clippy::all`, `pedantic`, `nursery`, and `cargo` are denied under `-D warnings`.
  - Widen numbers losslessly via `From` (`f64::from(x)`—never `as`); reserve `as` strictly for bounded narrowing paired with a
    narrow `#[allow(clippy::cast_possible_truncation, ...)]`, and prefer `div_ceil` / `saturating_*` / `wrapping_*`.
  - Never call `.unwrap()`—propagate errors or use `.expect("lowercase invariant")`. Bind intentionally ignored return values
    with `let _ = ...` (`unused_results = "warn"`).
  - `unsafe_code = "forbid"` is enforced workspace-wide; never introduce `unsafe` blocks or `#[allow(unsafe_code)]`.

### TypeScript, HTML, & CSS (`fractal-explorer-ui/`, `tools/linters/`)

- **Terser property mangling & `*api.ts` boundary (CRITICAL RELEASE INVARIANT):**
  - `vite.config.ts` mangles **every property ending in `_`** (`regex: /_$/`) in production builds, enforced by
    `project/mangling-underscore`:
  - **Wire/Worker interfaces MUST live in `src/api.ts`** (`**/*api.ts`), where trailing underscores are **forbidden** so
    WebSocket JSON keys and `WorkerMessage` fields are never mangled.
  - **Everywhere else in UI code (`*.ts` outside `*api.ts`, `*.config.*`, and `tools/linters/`):** Every class/type/parameter
    property, method, and accessor **must** end with `_` (`worker_`, `state_`, `sendColorSettings_()`). Return tuples
    (`[number, number, number]`) from internal helpers and define constants at module scope rather than `static readonly`
    fields.
- **TypeScript-only, zero-enum, & pure `assert` invariants:**
  - `.js`/`.jsx`/`.tsx` files (`project/no-js-files`) and TypeScript `enum`s (`project/no-ts-enum`) are forbidden. Export
    string constants from `*.types.ts`, import as `import * as Message from "./message.types"`, and type via
    `typeof Message.RESIZE`.
  - **Never put side effects inside `assert(...)`** (`project/no-side-effect-assert`): Terser `pure_funcs: ["assert"]` strips
    the entire call in release builds. Assign to a `const` variable first, then `assert(value, "...")`.
- **TypeScript & Oxlint idioms (`tsconfig.base.json`, `.oxlintrc.json`):**
  - Use inline `type` specifiers (`import { type WorkerMessage } from "./api"`), explicit `public`/`private` and `readonly`
    modifiers, explicit return types on exported functions, exhaustive `switch` statements, `undefined` instead of `null`, and
    bracket access on index signatures (`button.dataset["tabTarget"]`).
  - Naming (`project/identifier-case`, `unicorn/filename-case`): `kebab-case` filenames, `strictCamelCase` variables/functions
    (`_`-prefixed unused parameters), `PascalCase` types/classes, and `UPPER_CASE` module-level primitive `const`s.
  - Declare DOM listener methods as arrow class properties (`private readonly handleWheel_ = (event: WheelEvent) => { ... };`),
    explicitly type `const message: WorkerMessage = ...` before `worker.postMessage(message)`, and prefer `globalThis`,
    `Number.parseInt`/`parseFloat`, `.querySelector`, `.append()`/`.remove()`, and `for...of`.
- **HTML (`.htmlvalidate.json`):** `kebab-case` IDs/classes, explicit `type="button"` on `<button>`, `<label>` for static
  `<input>`, `<main>` landmark (`strict-html/require-main`), no inline styles/scripts (`strict-html/no-inline-script`), and
  **`strict-html/attr-sorted` attribute order**: `class`, `id`, `name`, `src`, `for`, `type`, `rel`, `href`, `value`, `title`,
  `alt`, `role`, then alphabetical (`aria-*`, `data-*`).
- **CSS (`.stylelintrc.json`):** `stylelint-config-standard` + **`stylelint-config-recess-order`**. Compose controls with
  `.ui-panel`, `.ui-interactive`, `.ui-element`, `.setting-row`, `.settings-group`, `.hidden`, `.active`, and `:root`
  `--color-*` variables; only touch `.style` in TS for dynamic user colors/gradients or `:root` custom properties.

### Python, TOML, & Markdown

- **Python (`tools/launcher/`, `.agents/`, `.ruff.toml`, `pyrightconfig.json`):** Python 3.11+ standard-library-only,
  `basedpyright` `strict`, docstrings on all public modules/classes/functions (`D`), full type annotations (`ANN`),
  `logging`/`sys.stdout.write` over `print()` (`T20`), and `pathlib` over `os.path` (`PTH`).
- **TOML (`.tombi.toml`):** Schema-validated and key-ordered via `tombi format` and `tombi lint --error-on-warnings`.
- **Markdown (`.rumdl.toml`):** Single `#` top-level heading (`MD041`), explicit language tags on fenced code blocks (`MD040`),
  and `<= 127` characters per line (`MD013`).
