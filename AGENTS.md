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
  (`clippy::cargo` also fails on duplicate transitive crate versions unless allowlisted in `.clippy.toml`).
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

- **Enforce invariants at construction, fail fast internally, sanitize externally:** Keep struct fields private whenever
  maintaining invariants (e.g., aspect-normalized `CartesianSpace`, clamped non-empty `Palette`). Express internal programmer
  preconditions with `.expect("lowercase reason")` / `unreachable!("reason")` in Rust and `assert(condition, "message")` in
  TypeScript. Clamp or log untrusted external inputs (network JSON, extreme user step counts, socket disconnects) gracefully
  without panicking.
- **Never weaken the gates:** Every style, naming, sorting, typing, mangling, and spelling rule is enforced by config files.
  Never relax linter/compiler configs, add broad suppressions, or pad `.cspell.json` to excuse avoidable abbreviations.

---

## Fast Workflow & Verification

Always use the repository's `Makefile` targets rather than improvising ad-hoc tool invocations (note: on Windows PowerShell
5.1, chain shell commands with `; if ($LastExitCode -eq 0) { ... }` rather than `&&`):

- **Auto-format & auto-fix:** `make fix`
  - Runs `prettier --write`, `ruff format`, `cargo +nightly fmt`, `taplo fmt`, `stylelint --fix`, `eslint --fix`,
    `ruff check --fix`, and `cargo clippy --fix`. (`htmlhint`, `markdownlint-cli2`, `cspell`, `taplo check`, `tsc`, and
    `pyright` are check-only.)
- **Full verification gate (mandatory before finishing any task):** `make check`
  - Runs spelling (`cspell`), formatting (`prettier`, `ruff`, `cargo +nightly fmt`, `taplo`), type-checking (`pyright`, `tsc`),
    linting (`stylelint`, `htmlhint`, `eslint`, `markdownlint-cli2`, `ruff`, `cargo clippy -- -D warnings`, `taplo`), and tests
    (`cargo test`).
- **ESLint zero-warning trap (CRITICAL):** `@typescript-eslint/naming-convention`, `simple-import-sort/*`, and
  `@typescript-eslint/no-unused-vars` are configured as `"warn"` in `eslint.config.js`, so `make check-lint-ts` exits `0` even
  when warnings exist, and `--debug` output is verbose. Always inspect output for zero warnings or run
  `npx eslint . --max-warnings 0` alongside `make check` whenever editing JS/TS files.
- **Targeted fast checks during iteration:**
  - Rust: `make check-format-rust`, `make check-lint-rust`, `make check-test-rs`
  - UI: `make check-types-ts`, `make check-lint-ts`, `make check-lint-css`, `make check-lint-html`
  - Python / Docs / Config: `make check-types-python`, `make check-lint-python`, `make check-spelling`,
    `make check-lint-markdown`, `make check-lint-toml`
- **Building vs. running the app:**
  - Non-interactive build verification: `make build-server-dev` or `make build-server-release`.
  - Interactive launchers (`make run-server-dev`, `make run-server-release`) spawn server processes and open a browser window,
    blocking until `SIGINT`—do **not** run them as synchronous test commands expecting exit.
  - **Release artifact hygiene:** `make build-server-release` (or `npx vite build`) generates `fractal-explorer-ui/dist/`.
    Debug builds omit it (`#[cfg_attr(debug_assertions, allow_missing = true)]`). Always remove `fractal-explorer-ui/dist/` (or
    run `make clean`) after standalone release/UI builds so generated HTML does not trigger VS Code `htmlhint` diagnostics
    (`"htmlhint.ignoreGitignore": true`).

---

## Repository Architecture & Key Invariants

### Backend (`fractal_explorer/src/`)

- **`main.rs` & `api.rs`:** Axum server listening on `127.0.0.1:3000`, streaming binary frames on `/ws/stream_fractal` and
  deserializing compact JSON `ClientMessage`s. Single-client access is guarded via `AtomicBool`.
- **`render/` (`handle.rs`, `renderer.rs`, `task.rs`, `work.rs`, `pass.rs`) & `thread_worker.rs`:**
  - `Renderer` coordinates `WORKER_COUNT` (`32`) `ThreadWorker<RenderTask>` threads over capacity-1 `sync_channel`s.
  - `PASSES` progresses through 9 passes: `64x64`, `16x16`, `4x4`, `2x2`, and `1x1` subsampling, followed by `2x2`, `4x4`,
    `8x8`, and `16x16` supersampling.
  - Workers check `interrupt_flag` (`NONE`, `SPLIT`, `CANCEL`) on every pixel and every supersample iteration. On `Complete`,
    `Renderer` sends `SPLIT` to the active worker with the highest `samples_remaining`. On `Render`/`Pause`, `Renderer` sends
    `CANCEL` to all active workers and folds all queued messages in `wait_for_workers()` before starting a fresh render.
  - Any modification to `PASSES`, `RenderPass::samples_remaining`, or `RenderWork::split` **must** preserve sample-accounting
    and disjoint-bounds invariants verified by unit tests in `pass.rs` and `work.rs`.
- **`safe_image.rs`:** `SafeImage` wraps `UnsafeCell<Vec<u32>>`; `SafeImageView` splits along the longer axis
  (`is_landscape()`) into strictly disjoint sub-rectangles for lock-free concurrent writes (`set_pixel`, `fill_rect`).
- **`cartesian_space.rs` & `fractals/`:** `CartesianSpace` expands bounds (`normalize()`) to preserve square pixels across
  aspect ratios and caches both `scale` and `scale_inv`. `CycleDetector` runs Brent's power-of-two tortoise/hare check with
  intentional bitwise `f64` equality (`#[allow(clippy::float_cmp)]`—false negatives only cost extra iterations, whereas
  epsilon-based false positives corrupt fractal boundaries).
- **`palette.rs`:** Pre-computes cyclic `Rgb` lookup vectors wrapped in `Arc<Palette>`, clamping per-stop steps to
  `MAX_STEPS_PER_COLOR` (`100_000`) with `saturating_add` and falling back to single-color white when empty or zero-stepped so
  modulo indexing in `get_color` can never panic.

### Frontend (`fractal-explorer-ui/`)

- **Main thread (`main.ts`, `mouse.controller.ts`, `settings/`):** Transfers `#fractal-canvas` via
  `transferControlToOffscreen()` to `client.worker.ts`, forwards `resize`, `mousedown`/`mousemove`/`mouseup`, and non-passive
  `wheel` events as `WorkerMessage`s, and synchronizes initial tab settings (`FractalTabSettings`, `ColorTabSettings`) with the
  worker during construction.
- **Worker (`client.worker.ts`):** Owns the `WebSocket` (`binaryType = "arraybuffer"`), queues `ClientMessage`s in
  `messageQueue_` while `WebSocket.CONNECTING` (flushing on `open`), copies incoming binary frames via a `Uint32Array` view
  into `ImageData.data.buffer` (`buffer_.set(incomingImageBuffer)`), and coalesces `putImageData` onto `requestAnimationFrame`.
- **Wire protocol lockstep (`api.ts`, `message.types.ts`, `fractal.types.ts` <-> `api.rs`):** Discriminants use compact numeric
  strings (`"0"`, `"1"`, ...). Update TypeScript types, Rust `#[serde(...)]` attributes, and `api.rs` deserialization unit
  tests in lockstep whenever touching messages.

---

## Strict Coding & Style Standards

### All Files

- **Formatting (`.editorconfig`, `.prettierrc.json`):** Maximum **127 characters** per line everywhere, UTF-8, `LF` endings,
  final newline, 2-space indent (`Makefile` uses tabs; Markdown preserves intentional double-space line breaks).
- **Spelling (`.cspell.json`):** All code identifiers, comments, config files, and docs are spell-checked. Use complete words
  (`removeButton`, `queryParameters`, `incomingImageBuffer`). Never add abbreviations or typos to `.cspell.json`; if a genuine
  technical term is needed, scope it under `languageSettings` when possible and wrap custom `"words"` lists in
  `/* cSpell:disable */ ... /* cSpell:enable */` so `.cspell.json` itself passes `cspell`.

### Rust (`fractal_explorer/`)

- **Edition, modules, & imports (`.rustfmt.toml`):**
  - Rust 2024 (`edition = "2024"`, `resolver = "3"`), formatted with `cargo +nightly fmt` (`tab_spaces = 2`, `max_width = 127`,
    `comment_width = 127`, `wrap_comments = true`, `use_small_heuristics = "Max"`, `imports_granularity = "Module"`,
    `group_imports = "StdExternalCrate"`). Use Rust 2024 `let`-chains to flatten nested conditionals.
  - **Never create `mod.rs` files:** Place `foo.rs` alongside `foo/bar.rs` (see `fractals.rs` + `fractals/`, `render.rs` +
    `render/`). Keep child `mod` items private and re-export only the minimal facade via `pub use`; use `pub(crate)` for
    helpers shared only inside a subsystem.
  - Separate imports into three blank-line-delimited groups: `std`, external crates, and `self`/`super`/`crate` (prefer
    `super::` for sibling submodules, `self::` in `main.rs`, and `crate::` across top-level modules).
- **Idiom & type conventions:**
  - **Use struct-style enum variants (`Variant { field: Type }`), never positional tuple variants (`Variant(Type)`):** Every
    data-carrying enum in this codebase (`Command`, `Message`, `Fractal`, `FractalDescriptor`, `ClientMessage`, `RenderResult`)
    uses named fields.
  - Mark pure constructors, getters, and integer geometry transformations `const fn`.
  - Derive traits in alphabetical order (`#[derive(Clone, Copy, Debug, Eq, PartialEq)]`) wherever applicable
    (`missing_copy_implementations` and `missing_debug_implementations` are enabled in workspace lints), and document public
    types and non-obvious invariants with `///` doc comments (`missing_docs` is enabled in workspace lints).
- **Strict lints & safety (`Cargo.toml`):** `clippy::all`, `pedantic`, `nursery`, and `cargo` are all active and denied under
  `-D warnings`.
  - **Numeric casts & overflow:** Always widen losslessly via `From` (`f64::from(x)`, `u64::from(x)`, `u32::from(x)`—never
    `as`). Reserve `as` strictly for bounded narrowing (`as u8`, `as usize`) paired with a narrow item-level
    `#[allow(clippy::cast_possible_truncation, ...)]`. Prefer `div_ceil`, `saturating_sub`, `saturating_mul`, `saturating_add`,
    and `wrapping_add` over unchecked integer arithmetic.
  - **Errors & return values:** Never call `.unwrap()` (`unwrap_used = "warn"`)—propagate errors or use
    `.expect("descriptive lowercase invariant")`. Never silently discard non-`()` results (`unused_results = "warn"`)—bind
    `let _ = ...` explicitly when ignoring is intentional.
  - **`unsafe` discipline:** Minimize `unsafe` (`unsafe_code = "warn"`). Every `unsafe` block and `unsafe impl` requires a
    local `#[allow(unsafe_code)]` on the narrowest item and a `# Safety` doc section stating the exact aliasing, bounds, or
    concurrency invariant.

### TypeScript, HTML, & CSS (`fractal-explorer-ui/`)

- **Terser property mangling & `*api.ts` boundary (CRITICAL RELEASE INVARIANT):**
  - `vite.config.ts` mangles **every property ending in `_`** (`regex: /_$/`) during production builds (Vite dev mode does not
    mangle, so violations break release builds silently if unchecked). `eslint.config.js` enforces this via
    `mangling/naming-convention`:
  - **Wire/Worker interfaces MUST live in `src/api.ts`** (matching `**/*api.ts` in `eslint.config.js`): Inside `*api.ts`,
    trailing underscores are **forbidden** (`error`) so serialized WebSocket JSON keys and `WorkerMessage` fields are never
    mangled. Never place wire-protocol interfaces in `*.types.ts` or other files, or ESLint will force `_` suffixes and corrupt
    runtime messages.
  - **Everywhere else (`*.ts` outside `*api.ts` and `*.config.*`):** Every `classProperty`, `classMethod`, `typeProperty`,
    `typeMethod`, `parameterProperty`, and `accessor` **must** end with a trailing underscore (`worker_`, `state_`,
    `sendColorSettings_()`).
  - Return **tuples** (`[number, number, number]`, `[HTMLInputElement, HTMLInputElement]`) rather than ad-hoc object types from
    internal helpers so return types do not require `_`-suffixed property names.
  - Define constants at module scope (`const DEFAULT_STEPS = 256;`) rather than `static readonly` class fields.
- **Zero-enum discriminated unions:**
  - **Never use TypeScript `enum`** (emits runtime objects that impede Terser constant inlining). Export primitive string
    constants from `*.types.ts` (`export const RESIZE = "0";`), import as a namespace
    (`import * as Message from "./message.types";`), and reference via `typeof Message.RESIZE` in `api.ts`.
- **Assertions & Terser `pure_funcs`:**
  - Validate DOM queries and state preconditions with `assert(condition, "message")` from `assert.ts`.
  - **Never put side effects inside `assert(...)`:** `vite.config.ts` sets `pure_funcs: ["assert"]`, stripping the entire call
    expression from production builds. Always evaluate into a `const` variable first, then `assert(value, "...")`.
- **TypeScript, Prettier, & Unicorn idioms (`tsconfig.base.json`, `eslint.config.js`, `.prettierrc.json`):**
  - Strictness flags: `strict`, `strictTypeChecked`, `stylisticTypeChecked`, `noUncheckedIndexedAccess`,
    `exactOptionalPropertyTypes`, `noPropertyAccessFromIndexSignature`, and `verbatimModuleSyntax`.
  - Sorted imports without file extensions (`simple-import-sort`) and inline `type` specifiers
    (`import { type WorkerMessage } from "./api";`).
  - Formatting: double quotes, semicolons, `arrowParens: "avoid"` (`x => ...`), and `experimentalOperatorPosition: "start"`
    (leading `|`, `&&`, `||` on wrapped lines).
  - Naming: `strictCamelCase` for variables/functions/parameters (prefix intentionally unused parameters with `_`),
    `PascalCase` for types/classes, and `UPPER_CASE` mandatory for module-level `const` primitives (`string`, `number`,
    `boolean`). Keep helper/controller classes module-private (`MouseController`, `Tab`, `ColorStop`, `FractalClient`) and
    export focused `initialize*(...)` entry points or `*TabSettings` classes.
  - Use `undefined` instead of `null` (`unicorn/no-null`); initialize nullable class properties explicitly as
    `private state_: ClientState | undefined = undefined;`; access index-signature objects like `dataset` with brackets
    (`button.dataset["tabTarget"]`).
  - Declare methods passed directly to `addEventListener` as arrow class properties
    (`private handleWheel_ = (event: WheelEvent) => { ... };`) and internal methods as standard class methods; use block bodies
    `() => { doWork(); }` for void-returning arrow callbacks and concise single-line `if (!ready) return;` guards.
  - Explicitly type worker payloads (`const message: WorkerMessage = ...`) before calling `worker.postMessage(message)`, since
    `postMessage` accepts `any`.
  - Follow `eslint-plugin-unicorn`: `globalThis` over `window`, `Number.parseInt` / `Number.parseFloat`, `.querySelector` over
    `.getElementById`, `.append()` / `.remove()`, and `for...of` loops over `.reduce()` or `.forEach()`.
- **HTML (`.htmlhintrc`):** Lowercase tags/attributes, double-quoted values, `dash-case` IDs and classes, explicit
  `type="button"` on every `<button>`, `<label>` required for any static `<input>` (`input-requires-label`), `<main>` required,
  no inline styles or scripts, and **`attr-sorted` canonical attribute order**: `class`, `id`, `name`, `src`, `for`, `type`,
  `rel`, `href`, `value`, `title`, `alt`, `role`, followed alphabetically by any other attributes (such as `aria-*` and
  `data-*`, e.g., `class="..." type="button" data-tab-target="..."` and `<link rel="stylesheet" href="..." />`).
- **CSS (`.stylelintrc.json`):** Must pass `stylelint-config-standard` and **`stylelint-config-recess-order`** (positioning ->
  display/flex/gap -> box-sizing/width/height -> padding/margin/overflow/resize -> typography ->
  background/color/border/outline -> transitions). Compose UI controls with `.ui-panel`, `.ui-interactive`, `.ui-element`,
  `.setting-row`, `.settings-group`, `.hidden`, and `.active`, using `:root` `--color-*` variables. Only set `.style` in JS for
  runtime user-chosen colors/gradients or `:root` custom properties (apart from `createInput` width sizing in `ui.utils.ts`).

### Python, TOML, & Markdown

- **Python (`tools/launcher/`, `.ruff.toml`):** Python 3.11+, standard-library-only runtime, `pyright` `strict` mode, Ruff
  2-space indent, double quotes, 127-char width, `isort` with `lines-after-imports = 2` before classes/functions, docstrings on
  all modules/classes/functions (`D`), full type annotations (`ANN`), `logging`/`sys.stdout.write` instead of `print()`
  (`T20`), and `pathlib` over `os.path` (`PTH`).
- **TOML (`.taplo.toml`):** `taplo` enforces `column_width = 127`, `array_auto_collapse = false`, `reorder_keys = true`, and
  `reorder_arrays = true`.
- **Markdown (`.markdownlint-cli2.jsonc`):** Single `#` top-level heading on line 1 (`MD041`), explicit language tags on all
  fenced code blocks (`MD040`), and `<= 127` characters per line (`MD013`, Prettier `proseWrap: "always"`).
