# Architecture, Verification Strata, & Core Laws

This guide defines the repository's verification stratification, Separation of Concerns (SoC)
boundaries, and structural reading order across Rust, TypeScript, and Python.

## 1. Verification Stratification (`S0 -> S1 -> S2 -> Architect`)

Self-verifying repositories that contain custom linters, contract generators, and agentic review
workflows must separate shipping runtime code from static verifiers and governance playbooks
_(analogous to Tarski's object-language vs. metalanguage separation)_. Without that boundary,
shipping artifacts accrue tooling bloat and code agents can weaken a check in the same layer they
are editing.

Repository files, packages, and Target-DAG nodes partition declaratively in root `project.toml`,
paired with `100%`-portable framework lint policy in `tarski.toml`:

```mermaid
flowchart LR
  S0["S0: Verification Kernel (tools/tarski, tools/vscode-tarski, tools/ci, tools/tasks)"]
  S1["S1: Shipping Runtime & Types (crates/*, fractal-explorer-ui)"]
  S2["S2: Governance, Review, & Smoke (AGENTS.md, docs/*, .agents/*, fractal-explorer-ui/tests/)"]
  S3["Architect Oracle (ask_question & SPEC_CONFLICT)"]
  S0 -->|"Gates DAGs, Stepdown, contracts, tests, & thresholds"| S1
  S0 -->|"Gates fences, proof-ref anchors, budgets, & specimens"| S2
  S2 -->|"Audits semantic SoC, duplication, & S0/Gov diffs"| S1
  S3 -->|"Authorizes trade-offs & spec changes"| S2
```

- **Strata vs. Intra-`S1` Execution Rings:** Strata (`S0`, `S1`, `S2`) partition **files and
  packages**, whereas execution rings (`Hot Data Plane`, `Pure Functional Core`, and
  `Imperative Host Shell`) partition crates, modules, and functions _within_ `S1`.
- **Acyclic Import Isolation Matrix:**
  - **`S0` imports only `S0`:** `tools/tarski`, `tools/vscode-tarski`, `tools/ci`, and `tools/tasks`
    read `S1` and `S2` files solely as inert source text and ASTs, never linking `S1` crates or
    executing `S2` modules. `tools/tarski` is excluded from root `[workspace] members` with its own
    `Cargo.lock` and `deny.toml` so AST parser crates (`syn`, `oxc_parser`, `ruff_python_parser`,
    `pulldown-cmark`) never enter `S1`.
  - **`S1` imports only `S1`:** Shipping Rust crates and frontend code enforce strict dependency
    minimalism (`fractal_core` zero deps; `fractal_engine` zero I/O, `serde`, `tokio`, or wall-clock
    deps; `fractal_state` pure `serde` DTOs and fallible `TryFrom` validation with zero
    `tokio`/`axum`; `fractal-explorer-ui` zero runtime npm deps; `panic = "abort"` in release).
  - **`S2` may invoke `S0` and `S1`:** Adversarial review workflows and production bundle smoke
    tests consume `S0` AST digests and built `S1` bundles, while neither `S0` nor `S1` imports `S2`.

## 2. Core Engineering Axiom & Zero-Ceremony Suppression Ban

- **Core Engineering Axiom:** Write zero production code or synthetic tests for unreachable states;
  handle every reachable external state once at a single entry boundary.
  - _Why:_ Re-checking already-validated invariants across inner layers obscures real authority,
    inflates hot paths, and creates untestable dead branches.
  - _Anti-pattern:_ Checking `.is_finite()` after `serde_json` deserialization (JSON rejects `NaN`
    and `Infinity` at parse time) or silently returning `undefined` when an internal invariant is
    violated.
- **Zero Naked Suppressions:**
  - Delegate Rust lint exceptions exclusively to `rustc` and Clippy via
    `#[expect(lint_name, reason = "...")]` so the compiler fails automatically once the underlying
    exception disappears. Ban `#[allow]` and reason-less `#[expect]`.
  - Hard-ban naked non-Rust suppressions repo-wide (`oxlint-disable`, `eslint-disable`,
    `@ts-ignore`, `@ts-expect-error`, `@ts-nocheck`, production `as unknown as`, `# noqa`,
    `# ruff: noqa`, `# type: ignore`, `# pyright: ignore`, and `# pyright:` mode/rule directives),
    exempting only TypeScript test modules (`*_test.ts`, `**/testing/**`, `**/tests/**`) and
    `allowed_suppression_paths` in `tarski.toml` and `project.toml`
    (`src/core_worker/worker_transport.ts` plus the 4 declarative Python JSON/TOML boundary
    decoders).
- **PR Threshold Protection (`tarski check-thresholds`):** Pull-request CI compares linter,
  formatter, `tarski.toml`, and `project.toml` ceilings against the base branch (`fetch_depth = 0`)
  and rejects any PR touching `S1` files that relaxes numeric complexity, line-count, print-width,
  stem-count, or byte-budget limits, appends `allowed_suppression_paths` or
  `binary_asset_extensions` entries, or reintroduces a `tarski_waivers.toml` waiver file.

## 3. Separation of Concerns: Three Laws & Axis A / B Boundaries

### Three Normative SoC Laws

1. **Law 1 — Functional Core, Imperative Shell:** Keep state machines (`RenderCoordinator`,
   `IdleTracker`), coordinate/color math, and wire validation pure, deterministic, and
   clock/I/O-injected; keep OS threads, sockets, filesystems, and DOM shells thin.
2. **Law 2 — Control Plane vs. Hot Data Plane:** Parse, validate, allocate, and branch on modes once
   per command, pass, or row—never per pixel or sample. Inside hot loops, register/cache locality
   and lock-free `Release`/`Acquire` co-ownership (`SafeImage` + `DirtyTileBatch`) always override
   micro-SoC; never split register-resident SIMD or supersampling loops for line-count cosmetics.
3. **Law 3 — Single State Owner & Explicit Injection:** Pass container elements, read-only state
   slices, and typed callbacks explicitly into leaf modules. Never trap authoritative state in
   write-only DOM closures, scatter global `document.querySelector` lookups, or mix domain math into
   DOM/HTTP/OS glue.

### Decidable Axis A Boundaries vs. Semantic Axis B Review

- **Strictly Triangular Dependency Graphs (`0` Cycles):** Maintain `0` cycles across Strata, Cargo
  crates, `tsc -b` packages, TypeScript modules, and intra-crate Rust `mod` graphs (treating
  `#[cfg(test)]` modules as leaf sinks and ignoring pure `mod child; pub use self::child::{...};` or
  `pub use self::child::*;` facade re-exports).
- **Deep Modules, `<= 12` General Directory Stems, & Physical `read_file` Budgets:** Keep internal
  visibility narrow (`pub(crate)` / `pub(super)` / private in Rust; ES2022 `#private` in TypeScript;
  `_private` in Python) and cap general module directories at `<= 12` logical stems (folding both
  `<stem>_test.*` siblings and `<stem>_test/` multi-file test directories into `<stem>`, allowing
  `0`-file grouping parent directories while banning empty directories, and exempting registered
  horizontal peer families such as fractal kernels as well as configured binary raster/font assets
  in `[general].binary_asset_extensions`).
  - _Single-window `file-budget` (`<= 800` lines & `<= 46,080` bytes):_ Every hand-authored tracked
    file stays within a single `read_file` window (exempting lockfiles, generated
    `.github/workflows/ci.yaml`, emitted `*_api.ts`, and configured binary assets in
    `[general].binary_asset_extensions`), guarded by `check-thresholds` in `tarski.toml`.
  - _Anti-sharding rule:_ Split a growing directory or module only along a genuine domain
    sub-concept. Never create single-file pass-through folders, `index.ts` barrels, or `utils` /
    `common` / `helpers` / `shared` grab-bag hubs just to stay under `12` stems or `800` lines.
  - _Deterministic directory casing (`dir-naming`):_ Use `snake_case` directory segments inside
    `src/`, `tests/`, `examples/`, and `benches/` trees, `<stem>_test/` suites, Cargo
    crate/workspace directories (`Cargo.toml`), and Python package directories (`__init__.py`); use
    `kebab-case` everywhere else (npm package roots, `.agents/skills/*`, `.github/actions/*`,
    `docs/*`, and root dot-directories).
  - Delegate unused-code detection natively to `rustc`, `knip`, and `ruff`.
- **Axis B & Telemetry:** `review-loop` audits semantic single-secret cohesion and control-plane
  duplication, while `just metrics` (and `tarski digest`) reports non-blocking Git co-change pairs
  lacking static imports, commit locality, `> 500`-line `S1` production modules (early split radar
  without a blocking `500`-line cliff), surface ratios, active suppressions, and UI bundle byte
  sizes.

## 4. Uniform Geometry, Domain Types, & Call-DAG Stepdown

- **`100` Columns & `2` Spaces Everywhere:** Every source file, config, stylesheet, HTML template,
  Markdown prose paragraph, and fenced code block under `docs/**` uses `100`-column print width and
  `2`-space indentation. Uniform `2`-space indentation keeps side-by-side `100`-column diffs compact
  without per-language code-fence rules.
- **Invariant-Bearing Domain Types & Word-Cased Acronyms:**
  - Encode real invariants in zero-cost types (`NonZeroU32`, `PassMask`, `Duration`, `Size<T>`,
    `Point<T>`, `Rect<T>`), using natural English qualifiers (`cssWidth` vs. `backingWidth`,
    `IDLE_TIMEOUT_MS`) only when two coordinate spaces or units could be confused. Skip Hungarian
    suffix tables (`_px`, `_rad`) and TypeScript `number & { brand }` wrappers, which lose brands on
    arithmetic and inhibit minifier inlining.
  - Ban `>= 2` positional `bool` / `boolean` parameters on module-public signatures across Rust
    (`pub` / `pub(crate)`), TypeScript (`export` functions and public methods), and Python (non-`_`
    functions and methods; use named `readonly` options/structs or Python keyword-only `*` flags via
    `no-ambiguous-bool-params`).
  - Word-case acronyms across all languages: `Rgb`, `Http`, `Wasm`, `Simd`, `WebGpu`, `Ui`,
    `rgbToHex` (allowing single-letter axis prefixes like `XAxis` and digit boundaries like
    `Canvas2D`).
- **Definition-Time-Aware Public-First & Same-Tier Call-DAG Stepdown:**
  1. **Top import band:** Keep imports (and non-test `mod` declarations or lexically scoped
     `macro_rules!` in Rust) at the top of the file.
  2. **Co-located types allowed:** Place helper structs/interfaces/constants near the consumers they
     serve rather than forcing rigid file-wide type-vs-function buckets.
  3. **Public-First & Per-Block Call-DAG Stepdown:** Order functions and methods by descending
     visibility (`pub` > `pub(crate)`/`pub(super)` > private in Rust; `export`/`public` >
     private/`#private`/`_private` in TypeScript and Python). At TypeScript and Python module scope,
     private items evaluated eagerly at module load (`const` initializers, `class extends`,
     decorators, Python default arguments—stopping walks at nested function/method/arrow boundaries)
     precede their evaluator, while call-time helpers sit below public APIs. Within each visibility
     tier, callers precede their same-tier, same-receiver helpers (`self.*`, `Self::*`, `this.#*`,
     `this.*`), condensing mutual recursion via Tarjan SCCs. Ban nested named `fn`, `function`, and
     `def` declarations inside production function and method bodies (`no-nested-named-fns`) so
     helpers lift into Stepdown-verified module or private scope.
  4. **Tail anchors & commutative sets (`config-sorted`):** Place
     `#[cfg(test)] #[path = "..."] mod tests;` and `if __name__ == "__main__":` strictly last. Sort
     only commutative sets (`#[derive(...)]`, import specifiers, priority-sorted HTML attributes,
     spelling dictionaries, Cargo `[lints.rust]` / `[lints.clippy]` preserving the `priority = -1`
     group header band, `.clippy.toml` `[[disallowed-*]]`, `.oxlintrc.json` `"rules"`, `tarski.toml`
     `[[thresholds]]`, and `project.toml` `[topology]` string arrays—keeping `project.toml`
     `[[targets]]` in topological stratum/DAG order) alphabetically.
- **Drop-Safe Lifecycle Field Ordering:** Order struct/class fields as
  `Config -> Handles -> Mutable State -> Caches`, never disturbing explicit-`Drop` guards
  (`InstanceLockGuard`, `ThreadWorker`, `RenderHandle`), implicit RFC-1857 drop-order structs
  (`Renderer` declaring `workers` before `receiver`), or `#[repr(C)]`/SIMD layouts.

## 5. Six-Rung Comment Lowering Ladder

Lower invariants to the lowest-numbered rung that can express them before writing prose:

1. **Invariant-bearing types & redacted `Debug`** (`NonZeroU32`, `PassMask`, `"<redacted>"`).
2. **Executable paired assertions** (`assert!`, `.expect("lowercase reason")`, pure
   `assert(cond, "msg")`).
3. **Cohesive sub-types & deep modules** with clear domain names.
4. **Concise module doc headers (`//!` / `/** ... */` / `"""..."""`)** on crate roots (`lib.rs`,
   `main.rs`) and non-obvious modules—never forced boilerplate on self-explanatory files—with
   AST-verified `[Symbol]` links.
5. **`1–3` line math or memory-ordering notes & bidirectional proof parity
   (`proof-symbol-parity`):** Proof files under `docs/proofs/` carry unique `<domain>_<NN>_*.md` IDs
   (`math_01`, `concurrency_01`), cited via canonical short `<id>#<slug>` anchors—whole-line
   ``/// `proof-ref: math_01#<slug>` `` (or `//!`, TS JSDoc ``* `proof-ref: math_01#<slug>` ``) doc
   pills preceded by a blank doc-comment separator line or adjacent `proof-ref:` pill, or standalone
   `// proof-ref: concurrency_01#<slug>` / `# proof-ref: <id>#<slug>` plain comments (zero `"See "`,
   parens, or trailing periods). Every `##` theorem heading in `docs/proofs/*.md` must have `>= 1`
   live non-test `proof-ref:` citation and an AST-verified `**Symbols:**` inventory.
6. **Bulleted precondition-by-precondition `// SAFETY:` proofs** on every `unsafe` block.

Ban operational narration that restates code, `# Panics` prose on obvious `assert!` calls, changelog
history comments, ASCII divider banners, commented-out code, and untracked `TODO`s.
