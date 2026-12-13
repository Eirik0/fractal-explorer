# Style Guide, Domain Proofs, & Static Verification Roadmap

Authoritative architectural specification, domain mathematical and concurrency proof corpus,
isolated Stratum `S0` static verifiers (`tools/repo_lint` + `tools/py_repo_lint`), polyglot
toolchain upgrade, and 3-milestone codebase overhaul—executed immediately following Phase 2a
(`crates/` Cargo workspace, AVX2/NEON SIMD dispatch, `RenderCoordinator`, and two-tier `check-deep`)
and ahead of Phase 2b (`tsc -b` composite `core-{protocol,dom,worker}` UI packages and
`AppStateSnapshot`).

---

## 1. Governing Architecture & Core Laws

### 1.1 Verification Stratification (`S0 -> S1 -> S2 -> Architect`) & Import Isolation

Self-verifying repositories with custom analyzers, contract generators, and executable agentic
workflows require strict separation between shipping domain code, deterministic static verifiers,
and semantic governance _(object-code vs. metalanguage separation, briefly noted in
`docs/style/01_architecture_and_strata.md` after Tarski)_ so verification stays fast, bloat-free,
and immune to Goodhart reward-hacking. Repository files and packages partition into an ascending
hierarchy configured declaratively in root **`project.toml`** and **`repo_lint.toml`**:

```mermaid
flowchart LR
  S0["S0: Verification Kernel (tools/repo_lint, tools/py_repo_lint, tools/linters, tools/ci)"]
  S1["S1: Shipping Runtime & Types (crates/*, fractal-explorer-ui)"]
  S2["S2: Governance, Review, & Smoke (AGENTS.md, docs/*, .agents/*, bundle_smoke_test.ts)"]
  S3["Architect Oracle (ask_question & SPEC_CONFLICT)"]
  S0 -->|"Gates DAGs, Stepdown, contracts, tests, & thresholds"| S1
  S0 -->|"Gates fences, doc-ref anchors, budgets, & specimens"| S2
  S2 -->|"Audits semantic SoC, duplication, & S0/Gov diffs"| S1
  S3 -->|"Authorizes trade-offs & spec changes"| S2
```

- **Strata vs. Intra-`S1` Execution Rings:** Strata (`S0`, `S1`, `S2`) partition **files and
  packages**, whereas execution rings (`Hot Data Plane`, `Pure Functional Core`, and
  `Imperative Host Shell`) partition crates, modules, and functions _within_ `S1`.
- **Verification Precedence & Acyclic Import Isolation:** `S0` compiles and self-tests first
  (`just check-s0`), then gates `S0 U S1 U S2` during `repo_lint check`, `emit-contracts`, and
  `tools/py_repo_lint` Python `ast` verification; `S2` audits semantic Separation of Concerns,
  duplication, and `S0`/governance diffs; `S3` resolves architectural trade-offs. Compile and
  runtime imports obey an acyclic matrix: **`S0` imports only `S0`** (reading `S1` and `S2` solely
  as inert source text and ASTs), **`S1` imports only `S1`** (zero imports from `S0` or `S2`), and
  **`S2` may invoke `S0` and `S1`**, while neither `S0` nor `S1` ever imports `S2`.
- **Zero-Ceremony Suppression Ban & PR Threshold Protection:**
  - Delegate Rust lint exceptions **100% natively to `rustc` and Clippy** via
    `#[expect(..., reason = "...")]` (banning `#[allow]` and reason-less `#[expect]`).
  - Hard-ban naked suppressions repo-wide (`#[allow]`, `oxlint-disable`, `eslint-disable`,
    `@ts-ignore`, `@ts-expect-error`, production `as unknown as`, `# noqa`, `# type: ignore`,
    `# pyright: ignore`), exempting test-fake casts in TypeScript test and test-support files and
    tiny declarative `allowed_suppression_paths` lists in `project.toml`
    (`src/worker/worker_transport.ts` for zero-cost single-step `unknown -> ServerMessage` /
    `WorkerMessage` boundary narrowing) and `repo_lint.toml` (the declarative Python JSON/TOML
    boundary decoders under `tools/ci/`, `review_loop/`, and standalone `python -S` hook scripts
    under `.agents/skills/{git-workflow,socratic-qa}/scripts/`).
  - Run **`repo_lint check-thresholds --base <ref>`** on pull-request CI (with full Git history
    `fetch_depth = 0`) to reject any PR touching `S1` files that also relaxes net numeric
    complexity, line-count, print-width, stem-count, byte-budget ceilings, or
    `repo_lint_baseline.json` waivers across linter, formatter, `project.toml`, or `repo_lint.toml`
    configurations relative to `origin/main` (without forcing artificial per-commit `S0`/`S1`
    splitting).
- **Stratum `S0` (Deterministic Verifiers & Contract Generator):**
  - `tools/repo_lint/`: `#![forbid(unsafe_code)]` Rust binary **excluded from root
    `[workspace] members`** with its own `Cargo.toml`, `Cargo.lock`, CI `rust-cache` workspace
    entry, and `S0` `deny.toml` (`100%` `crates.io` crates—`syn`, `oxc_parser`, `pulldown-cmark`,
    `toml`, and cross-OS release symbol inspection—so AST parser crates never enter `S1`'s lockfile
    or `multiple-versions = "deny"` policy), parameterized declaratively by `project.toml` and
    `repo_lint.toml`.
  - Flat `tools/` siblings: `tools/py_repo_lint/` (standard-library Python 3.15 `ast`
    outline/suppression verifier `check.py` and `review-loop` Python AST digest extractor
    `digest.py`), `tools/linters/` (in-process TypeScript `oxlint` and `html-validate` plugins,
    using `plugin.ts` entrypoints so zero `index.ts` files exist repo-wide), and `tools/ci/`
    (declarative `.github/ci.toml` workflow compiler, change detector, gate evaluator, `.venv`-safe
    cleanup helper, and release packager), sitting alongside the non-kernel local HMR supervisor
    `tools/launcher/`.
- **Stratum `S1` (Zero-Bloat Shipping Libraries, Kernels, & Host Runtimes):**
  `crates/{fractal_core, fractal_engine, fractal_state, fractal_server}` (plus planned
  `fractal_wasm`, `fractal_math`, `fractal_formula`, and opt-in `fractal_gpu`) and
  `fractal-explorer-ui/`. Enforces strict runtime minimalism (`fractal_core` zero deps;
  `fractal_engine` zero I/O, `serde`, `tokio`, or wall-clock deps; `fractal_state` pure `serde` DTOs
  and validation with zero `tokio`/`axum` or embedded TypeScript codegen; `fractal-explorer-ui` zero
  runtime npm deps; zero Python in shipping artifacts; `panic = "abort"` in release builds).
- **Stratum `S2` (Governance Steering, Adversarial Review, Telemetry, & Smoke Suites):**
  `AGENTS.md`, `docs/{plans,style,proofs}/*`, `.agents/skills/*` (`review-loop` surfacing
  `S0`/governance diffs, new `#[expect]` attributes, mutation-test exclusions, and test removals),
  non-blocking `just metrics`, and `bundle_smoke_test.ts`.
- **Code–Specimen Separation Law:** Executable tests live in formatted, linted `*_test.{rs,ts,py}`
  siblings (with shared helpers in `*test_support.{rs,ts,py}`). Malformed or negative linter
  specimens live strictly inside inline string literals or inert `.txtar` archives—never as loose
  source files visible to compilers or formatters.

### 1.2 Separation of Concerns (SoC), Deep Modules, & Evolutionary Telemetry

Separation of Concerns splits into decidable **Axis A** purity and dependency boundaries enforced in
CI, semantic **Axis B** domain-responsibility boundaries audited by `review-loop`, and non-blocking
evolutionary telemetry:

- **1. Axis A Exact Boundary & Purity Invariants (`just check`):**
  - **Strictly Triangular Dependency Graphs (`0` Cycles):** Enforce `0` dependency cycles across
    Strata, Cargo workspace crates, `tsc -b` packages, TypeScript modules, **and intra-crate Rust
    `mod` graphs** (resolving module paths from the AST module tree while treating `#[cfg(test)]`
    test modules as leaf sinks and ignoring pure `mod child; pub use self::child::*;` facade
    re-exports).
  - **Environment & Capability Sink Isolation:** Enforce `S1` crate dependency bounds and continuous
    `wasm32-unknown-unknown` portability checks on pure crates (`fractal_core`, `fractal_engine`,
    `fractal_state`); isolate Worker TypeScript checking to `WebWorker` globals without `DOM` types;
    confine `createElement`/`createElementNS` strictly to `*_dom.ts` builder modules while banning
    raw HTML string sinks (`innerHTML`, `outerHTML`, `insertAdjacentHTML`) and inline style
    mutations (including `style.cssText`); and keep `*_api.ts` contract files side-effect-free
    (allowing only type-only imports—including inline `import { type Foo }`
    specifiers—deep-`readonly` types/interfaces, and exported primitive-literal constants, paired
    with `src/worker/worker_transport.ts` outside `*_api.ts`).
  - **Deep Modules, `<= 12` General Directory Stems, & Native Dead-Code Delegation:** Keep internal
    items narrow (`unreachable_pub` in Rust paired with allowing `redundant_pub_crate` on
    crate-internal facades; ES2022 `#private` on TypeScript classes). Enforce **`<= 12` logical
    stems on general module directories** (folding `<stem>_test.*` into `<stem>`, allowing `0`-file
    parent folders that only group subdirectories while banning truly empty folders, and exempting
    registered horizontal peer-family directories such as fractal equations and custom linter
    plugins). **Anti-sharding rule:** split a growing directory only along a genuine domain
    sub-concept—never invent single-file pass-through folders or stuff unrelated concerns into
    grab-bag modules (`utils`, `common`, `helpers`, `shared`) or `index.ts` barrels just to stay
    under the stem cap. Delegate unused-export detection natively to `rustc`, `knip`, and `ruff`.
- **2. Three Normative SoC Laws (`docs/style/` & `AGENTS.md`):**
  1. **Functional Core, Imperative Shell:** Keep state machines (`RenderCoordinator`,
     `IdleTracker`), coordinate/color math, and wire validation pure, deterministic, and
     clock/I/O-injected; keep OS threads, sockets, filesystems, and DOM shells thin.
  2. **Control Plane vs. Hot Data Plane:** Parse, validate, allocate, and branch on modes once per
     command or pass; **register/cache locality and lock-free `Release`/`Acquire` co-ownership
     (`SafeImage` + `DirtyTileBatch`) always override micro-SoC inside hot loops**. Never split
     register-resident SIMD or supersampling inner loops in the name of line-count cosmetics.
  3. **Single State Owner & Explicit Injection:** Pass container elements, read-only state slices,
     and typed callbacks explicitly into leaf UI modules—never scattering global
     `document.querySelector` lookups or mixing pure domain math into DOM/HTTP/OS glue (scoping
     SG-3a UI cleanup to pure slider/bitmask math extraction out of `controls_dom.ts`, `#private`
     class encapsulation, and `Viewport`/controller/worker `AbortController` teardown while
     deferring `settings/*.ts` `mount*Settings` container-parameter plumbing and closure-state
     replacement to Phase 2b's `AppStateSnapshot` + `sync(state)` store so `settings/*.ts`
     signatures are refactored only once).
- **3. Axis B Semantic Concern & Duplication Review (`review-loop` `checklist.md` +
  `.agents/review_overlay.md`):** Reviewers check that modules hide a single cohesive design secret,
  eliminate control-plane duplication and commented-out code, and avoid premature splits that widen
  invariant-bearing private fields.
- **4. Non-Blocking Architectural & Bundle Telemetry (`just metrics`):** Walks Git history
  (filtering `.git-blame-ignore-revs`) alongside static module imports and production build outputs
  to report: _(1)_ high Git co-change file pairs with `0` static import path, _(2)_ per-commit
  file/package locality and directory stem counts, _(3)_ module exported-vs-private surface ratios,
  _(4)_ active Rust `#[expect]` and `allowed_suppression_paths` inventory, and _(5)_ minified UI
  `.js`/`.css` bundle byte sizes (tracking bundle growth without creating a `check-thresholds`
  catch-22 on feature PRs).

### 1.3 Co-Located `*_test.{rs,ts,py}` Siblings, Declarative Test Coverage, & Four-Command Oracles

- **Universal `snake_case` Code Filenames & Co-Located Test Gate:**
  - Standard source files across Rust, TypeScript, and Python share one `snake_case` stem convention
    (carving out standard tool entrypoints like Python `__init__.py`, `__main__.py`, `*.config.ts`,
    `*.d.ts`, `*.golden.json`, and Phase 10 `.wgsl` shaders), while package/tool folders, CLI flags,
    lint rule IDs, and HTML/CSS tokens stay `kebab-case`. Drop folder-redundant suffixes
    (`settings/color.settings.ts` -> `settings/color.ts`, `oxlint/identifier-case.rule.ts` ->
    `oxlint/identifier_case.ts`), reserving suffixes for **capability boundaries** (`*_api.ts`,
    `*_dom.ts`, `*_test.*`, `*test_support.*`) and **ungrouped role files** (`mouse_controller.ts`,
    `keyboard_controller.ts`, `worker/overlay_renderer.ts`).
  - **Executable-File Test Presence (Zero Source-Comment Pragmas):** Every production `.rs`, `.ts`,
    or `.py` file declaring one or more executable functions, methods, or kernel-generating macros
    (excluding abstract trait signatures, pure re-export facades, and `0`-function type/constant
    contracts) must be covered by a co-located `<stem>_test.*` sibling, an owning parent-module
    suite (such as `simd_test.rs` covering `simd/{avx2_fma,lanes,neon}.rs`), or declarative host/UI
    shell entrypoint lists in `project.toml` and `repo_lint.toml` (`src/main.ts`,
    `src/worker/client.ts`, `tools/launcher/dev.py`, plus the 5 pre-`AppStateSnapshot` mount shells
    `src/settings/{controller,fractal,general,overlay,render}.ts` until Phase 2b's
    container-injected refactor, while `src/settings/controls_dom.ts`, `src/assert.ts`,
    `src/worker/worker_transport.ts`, `tools/linters/oxlint/ast_queries.ts`, and
    `crates/fractal_server/src/server/session.rs` gain `<stem>_test.*` siblings immediately)—without
    scattering fragile `@covered-by` path comments across source files ahead of Phase 2b package
    moves. Every `<stem>_test.*` must match an existing `<stem>.*`, exempting declarative `S2` smoke
    suites (`bundle_smoke_test.ts`) in `project.toml`.
  - **Rust (`crates/**`, `tools/repo_lint/**`):** Production `.rs` files contain zero inline
    `#[cfg(test)] mod tests { ... }` bodies, mounting sibling unit tests via
    `#[cfg(test)] #[path = "<stem>_test.rs"] mod tests;` at the bottom of the file. `#[test]`
    functions use `<subject>_<behavior>` proposition names without a redundant `test_` prefix.
  - **TypeScript (`fractal-explorer-ui/`, `tools/linters/`):** Co-located `<stem>_test.ts` siblings
    executed natively on Node 26 (`node --test`) using `void describe(...)` and `void it(...)`,
    paired with `fast-check` property generators.
  - **Python (`tools/`, `.agents/skills/*/scripts/`):** Per-module co-located `<stem>_test.py`
    siblings executed via `uv run --locked pytest` (`def test_*` functions, `_`-prefixed helpers,
    typed `Protocol` fakes and `pytest.MonkeyPatch` under `basedpyright` `reportAny`, `tmp_path`,
    and `Hypothesis`).
- **Preserving `[[bin]]` Host Encapsulation & Single-Binary `tests/it/main.rs`:**
  - `fractal_server` stays `[[bin]]`-only (`src/main.rs` + `*_test.rs`, preserving private
    `AppState` without compiling `RustEmbed` twice) and is listed under `host_packages` in
    `project.toml`, permitting fast (`< 2 s`) ephemeral `127.0.0.1:0` loopback, explicit injected
    temp directories, and bounded deadline-polled waits while keeping `0`-socket / `0`-sleep purity
    mandatory across library packages.
  - Library crates consolidate black-box integration and release oracle suites into a single binary
    root per crate (`crates/<crate>/tests/it/main.rs`, gating heavy release-only numerical suites
    behind `#[cfg(feature = "deep-tests")]` so Tier-1 debug runs stay `< 2.0 s`) and run
    `cargo test --doc --locked` in `just check`.
- **Four-Command Verification Cadence & Stable Static Test Isolation:**
  - **Inner Loop (`just check-fast`):** Runs `repo_lint check`, Python `ast` outline checks, fast
    type checks, and `cargo nextest run` / `node --test` / `pytest` unit tests (skipping doc tests,
    Vite bundling, and `embed-assets`).
  - **Tier 1 (`just check`, `< 2.0 s` per-test timeout):** Runs full linters, contract freshness,
    pure-crate `wasm32-unknown-unknown` library checks (omitting `--all-targets` since test targets
    spawn OS threads), unit + doc tests, and production UI bundle + `embed-assets` checks. Test
    isolation uses **stable static environment settings and explicit per-test temp directories**
    (`.config/nextest.toml` `[env]` disabling system/global Git config and Proptest failure
    persistence alongside a `2 s` slow-timeout, `pytest` `tmp_path` + `GIT_*` stripping in
    `conftest.py`, and explicit temp-dir injection in host tests)—avoiding experimental `nextest`
    shell setup-scripts and global `USERPROFILE`/`LOCALAPPDATA` mutation.
  - **Tier 2 (`just check-deep`, `< 45 s` Miri, Cross-Arch Zero-`libm::fma` Symbol Gate, & Release
    Oracles):** Runs nightly `cargo miri test` on atomic and `+avx2,+fma` SIMD modules,
    `repo_lint check-symbols` over dedicated `[profile.release-symbols]` (`inherits = "release"`,
    `strip = "none"`, avoiding `target/release/` cache thrashing) across **both** the native host
    release binary (PE `.idata` imports + ELF/Mach-O dynamic/local symbols) **and** an unstripped
    `wasm32-unknown-unknown` release build of `fractal_engine` (proving `0` software `libm` /
    `compiler_builtins` `fma`/`fmaf` symbols even on Apple Silicon `macos-arm64` and
    `target-cpu=native` AVX2 hosts), and `--release --features deep-tests` algebraic, metamorphic,
    stateful-trace, and parser-totality oracles—staying fast enough to run locally on every
    `crates/` commit.
  - **Diff-Scoped Mutation Gate (`just check-mutants`):** Runs `cargo mutants` over the branch diff
    against `origin/main` in a dedicated recipe and PR CI job (`fetch_depth = 0`, skipping mass
    formatting/rename sweeps, with `.cargo/mutants.toml` setting `gitignore = true` and excluding
    mathematically equivalent fast-path and work-stealing heuristics).
  - **Artifact hygiene:** Production `tsconfig` graphs, Vite bundles, and `embed-assets` exclude all
    `*_test.*` and `*test_support.*` files.

### 1.4 Uniform `100`-Column / `2`-Space Geometry, Invariant Types, & Lexical Idioms

- **`100`-Column Print Width & Uniform `2`-Space Indentation Everywhere:**
  - Enforce **`100` columns** and **`2` spaces** uniformly across every language, configuration,
    stylesheet, template, and Markdown document in the repository (`.editorconfig`, `.rustfmt.toml`
    `max_width` and `comment_width`, `.oxfmtrc.json` with `"embeddedLanguageFormatting": "off"`,
    `.ruff.toml`, `.tombi.toml` pinned to `toml-version = "v1.0.0"` with `> 100`-column inline
    `{ ... }` tables expanded into standard TOML 1.0 tables / `[[disallowed-*]]` array-of-tables,
    and `.rumdl.toml` setting `[MD013] line-length = 100` with `tables = false` while keeping prose
    and code fences strictly `<= 100` columns). Uniform `2`-space indentation keeps side-by-side
    `100`-column diffs compact without inflating nested `match`/`switch`/DOM blocks or requiring
    per-language code-fence indentation rules.
- **Invariant-Bearing Domain Types & Natural Disambiguation (No Hungarian Suffix Tables or TS Brand
  Wrappers):**
  - Use native zero-cost domain types where they enforce real invariants (`NonZeroU32`, `PassMask`,
    `Duration`, `Size<T>`, `Point<T>`, `Rect<T>` in Rust)—skipping formal Hungarian unit-suffix
    tables (`_px`, `_css_px`, `_rad`, `_ulp`) and TypeScript `number & { brand }` wrapper modules
    (`units.ts`), which lose brands on arithmetic and fail to inline inside Terser loops. Use
    natural English qualifiers (`cssWidth` vs. `backingWidth`, or units on otherwise-ambiguous raw
    constants like `IDLE_TIMEOUT_MS`) only when two spaces or units could genuinely be confused.
- **Native Intra-Code Casing, Per-Language `_` Role, & ES2022 `#private`:**
  - **Rust & Python:** `snake_case` functions/variables (`as_*`/`to_*`/`into_*` and no `get_` prefix
    in Rust), `PascalCase` types/traits/classes/enum variants (struct variants in Rust), and
    `UPPER_CASE` constants.
  - **Per-language leading `_`:** Unused bindings only in Rust and TypeScript (allowing bare `_`
    discard parameters); module-private helpers and types in Python (`_parse`).
  - **TypeScript:** `strictCamelCase` functions/methods/variables/parameters/properties, **ES2022
    `#private` fields and methods** on classes (retiring trailing `_*` mangling suffixes across
    classes, public methods, interfaces, and object literals alongside `mangle.properties`, verified
    by `#private` minification assertions in `bundle_smoke_test.ts`), **all class
    `PropertyDefinition`s placed above `constructor()` in `readonly`-first order** (`readonly` data
    fields and any `#private` `readonly` hot-path `rAF` arrow callback such as
    `readonly #renderFrame`, followed by mutable data fields, matching JS
    `InitializeInstanceElements` execution order and using `{ signal }` + `#private` prototype
    methods for event listeners), deep-`readonly` interfaces and flat `UPPER_CASE`
    discriminant/bound constants in `*_api.ts`, `static` fields / `static {}` blocks / static-only
    classes banned via `project/class-encapsulation` and `typescript/no-extraneous-class` (`static`
    methods on stateful classes permitted for `private constructor()`—exempted in
    `project/class-encapsulation`—or `#private` slot access, preferring `export type { Foo }` +
    module functions otherwise), and named `readonly` return records preferred over homogeneous
    positional tuples.
  - **Word-cased acronyms everywhere:** `Rgb`, `Http`, `Wasm`, `Simd`, `WebGpu`, `Ui`, `rgbToHex`
    (allowing single-letter axis prefixes like `XAxis` and digit boundaries like `Canvas2D`).

### 1.5 Definition-Time-Aware Public-First + Call-DAG Stepdown, Lifecycle Fields, & Six-Rung Comments

- **`S0`-Enforced Public-First + Call-DAG Stepdown (`outline.rs` + Python `ast`):**
  - **1. Top module/import band:** Imports (and non-test `mod` declarations or lexically scoped
    `macro_rules!` in Rust) sit at the top of the file; intra-crate Rust `use` paths start with
    `crate::`, `self::`, or `super::` (identifying external crates from the crate's `Cargo.toml`) so
    `rustfmt` sorts them deterministically.
  - **2. Co-located types & `impl`s allowed:** Cohesive `struct` + `const` assertions +
    inherent/trait `impl` groups in Rust and local helper `interface` / `type` / `const`
    declarations directly above their consumer in TypeScript/Python are permitted without rigid
    file-wide type-vs-function buckets.
  - **3. Definition-time-aware Public-First & Same-Visibility-Tier Per-Block Call-DAG Stepdown:**
    - Free functions and methods alike obey **3-tier visibility in Rust** (`pub` >
      `pub(crate)`/`pub(super)` > `private`, exempting `#[cfg(test)]` helper methods at the bottom
      of `impl` blocks) and `export`/`public` > private/`#private`/ `_private` across TypeScript and
      Python modules and `class` blocks (authoring `macro_rules!` kernel templates such as
      `define_scalar_kernels!` in top-down order without expanding macros in `syn`).
    - At **both TypeScript and Python module scope**, private items referenced eagerly at module
      load / Temporal Dead Zone evaluation time (`const` initializers, `class extends` base classes,
      decorators, and Python default parameter values— **stopping TDZ dependency walks at nested
      function, method, and arrow boundaries** so exported rule/visitor object methods treat helper
      calls as call-time) naturally precede the item that evaluates them, while call-time-only
      private helper functions sit below the public API.
    - Within each visibility tier of a module or `impl`/`class` block, callers precede their
      **same-visibility-tier** helpers in top-down reading order—scoping method Call-DAG edges
      strictly to same-receiver, same-tier references (`self.*`, `Self::*`, `this.#*`, `this.*`,
      including callback value references such as `requestAnimationFrame(this.#renderFrame)`) when
      condensing mutual-recursion cycles via Tarjan SCCs, so lower-tier helpers calling higher-tier
      `pub` constructors/getters (`Self::new`) never conflict with Public-First, and excluding trait
      `impl`s and cross-struct companion views.
  - **4. Tail anchors & commutative sets:** `#[cfg(test)] #[path = "<stem>_test.rs"] mod tests;`
    (Rust) and `if __name__ == "__main__":` (Python) sit strictly last; alphabetical sorting applies
    strictly to commutative sets (`#[derive(...)]`, import specifiers, priority-sorted HTML
    attributes, spelling dictionaries, and dependency tables).
- **Drop-Safe Lifecycle Field Ordering:**
  - Order `struct` and `class` data fields by lifecycle
    (`Config -> Handles -> Mutable State -> Caches`), **never** disturbing explicit-`Drop` guards
    (`InstanceLockGuard`, `ThreadWorker`, `RenderHandle`), implicit RFC-1857 drop-order-sensitive
    structs (`Renderer` declaring `workers` before `receiver`), or `#[repr(C)]`/SIMD layouts.
- **Six-Rung Comment Lowering Ladder & Verified Doc References:**
  - Lower invariants in priority order: **(1)** invariant-bearing types & redacted `Debug` ->
    **(2)** split single-condition & paired codec `assert!` / `assert()` -> **(3)** cohesive
    sub-types & deep modules -> **(4)** concise module doc headers **on crate roots (`lib.rs`,
    `main.rs`) and non-obvious modules** (zero forced boilerplate headers on self-explanatory files;
    AST-verifying `[Symbol]` references when headers are written, paired with `cargo doc --no-deps`
    under `-D warnings`) -> **(5)** `1–3` line math/memory-ordering notes with verified `doc-ref:`
    links into `docs/proofs/` -> **(6)** bulleted precondition-by-precondition `// SAFETY:` proofs
    on every `unsafe` block with zero panics across `extern "C"`.
  - `repo_lint` verifies via `pulldown-cmark` that fenced code blocks inside `docs/**` stay within
    `100` columns.
  - Ban operational narration restating code, `# Panics` prose on obvious `assert!` calls,
    historical changelog comments, ASCII divider banners, commented-out code, and untracked `TODO`s.

### 1.6 Boundary Validation, Targeted `#[must_use]` Hygiene, `S0` Wire Contracts, & Zero-`libm::fma`

- **Checked Boundary Decoders, Full 12-Rule Type-Aware `no-unsafe-*`, & Resource Bounds:**
  - Validate untrusted external inputs once (`fractal_state/src/wire.rs` `TryFrom`,
    `WebSocketUpgrade` caps, `ServerAuth`, `http:`/`https:`/`blob:` URL allowlists, `unknown`-typed
    JSON and `MessageEvent<unknown>` boundary narrowing isolated inside
    `src/worker/worker_transport.ts` under all 12 type-aware `typescript/no-unsafe-*`
    rules—including `typescript/no-unsafe-type-assertion` with zero dead runtime JS schema-validator
    bloat—fail-fast `if (!(event.data instanceof ArrayBuffer)) { throw new TypeError(...); }` checks
    on binary WebSocket frames, `options.find(...)` `<select>` membership checks, and the
    declarative Python JSON/TOML boundary decoders) using overflow-safe checked arithmetic and
    non-panicking total parsers.
  - Type `tools/linters/oxlint/` with local closed ESTree discriminated unions (using narrow helper
    sub-unions or a `tools/linters/oxlint/**` `switch-exhaustiveness-check` override plus
    zero-`null` `!value || typeof value !== "object"` and `"type" in value` narrowing) so strict
    TypeScript and `no-null` rules pass with zero casts in production linter code; bound every loop,
    queue, and retry; split compound assertions; and wire `AbortController` (`{ signal }`) listener
    teardown on `Viewport`, input controllers, settings controller, and worker sockets.
- **Structured `S1` Error Enums, Redacted `Debug`, & Targeted `#[must_use]` Hygiene:**
  - Keep recoverable `S1` boundary errors modeled as zero-dependency enums implementing `Display` +
    `Error` with `"<redacted>"` `fmt::Debug` on token-bearing types, ban `std::process::exit`
    workspace-wide and `#![warn(clippy::print_stdout, clippy::print_stderr)]` via crate-root inner
    attributes on library crates (`fractal_core`, `fractal_engine`, `fractal_state`), and add static
    `Send + Sync` witnesses on shared core types (`Send` on `!Sync` `DirtyTileBatch`).
  - Replace workspace-wide `unused_results = "warn"` with `clippy::must_use_candidate = "warn"`,
    `clippy::let_underscore_must_use = "warn"`, and `rustc`
    `let_underscore_drop = "warn"`—eliminating ~40 noisy `let _ =` discards on builders and atomic
    updates while strictly protecting `Result`s, getters, and `#[must_use]` RAII guards
    (`InstanceLockGuard`, `DirtyTileBatch`, `ConnectionGuard`), using `drop(...)` for intentional
    best-effort `Result` cleanup and `let _unused = ...;` for `Copy` `#[must_use]` calls in
    `#[should_panic]` tests.
- **Compile-Time Determinism Guards, Cross-Arch Release-Symbol FMA Verification, & Symmetric `S0`
  Wire/Worker Contracts:**
  - Ban `HashMap`/`HashSet` at compile time via `.clippy.toml` alongside the existing `mul_add` ban,
    backing Tier 2 with `repo_lint check-symbols` across `[profile.release-symbols]` native host
    binaries and unstripped `wasm32-unknown-unknown` `fractal_engine` builds. Separate `0-ULP`
    IEEE-754 algebraic / hardware-FMA parity from `1–2 ULP` host-`libm` transcendental tolerances,
    and document both valid `NaN`-safe loop polarities (`while norm_sq < bailout_sq` for
    continuation; `if !(norm_sq < bailout_sq) { break; }` for early exit).
  - Generate deterministic deep-`readonly` TypeScript contract modules (`src/protocol_api.ts` and
    `src/worker/frame_api.ts`, configured declaratively in `project.toml` `[[contracts]]` with
    explicit source files, root DTO type names, and `const` names) directly from Rust
    `Serialize`/`Deserialize` DTOs and library `pub const` bounds
    (`fractal_state/src/wire.rs`—moving the 4 frame word-stride `pub const`s `FRAME_HEADER_WORDS`,
    `CURSOR_WORDS`, `SPLIT_WORDS`, and `COMPLETED_WORDS` out of `[[bin]]` `server/frame_encoder.rs`
    into `fractal_state::wire` so `unreachable_pub` stays clean while keeping `enum ClientMessage`
    private in `wire.rs`—plus `fractal_engine/src/render/config.rs`) via `repo_lint emit-contracts`:
    - Narrow wire thread counts from `usize` to `u32` DTOs validated into `NonZeroU32` domain
      commands (storing `NonZeroU32` in `RenderConfig`), and nest
      `ClientMessage::FractalSettings { fractal: FractalDescriptor }` symmetrically with
      `ServerMessage::Init` so every exported variant emits a uniform TS `interface` (stripping
      `Message`/`Descriptor` suffixes so `ServerMessage::Init` emits `ServerInit`).
    - Support externally tagged unit-only string enums (`RenderStrategyDescriptor`) and
      `u64`/`usize` contract `const`s whose literal value is `<= 2^53 - 1`, while rejecting
      `#[serde(flatten)]`, `#[serde(untagged)]`, unrecognized `#[serde]` attributes, multi-word
      (`_`) fields lacking camelCase mapping, `64`-bit/`usize` integer DTO fields (`u64`, `i64`,
      `u128`, `i128`, `usize`, `isize`, keeping `f64` coordinates), `const` values exceeding
      `2^53 - 1`, and `Option<T>` fields lacking explicit `skip_serializing_if`, verified by
      round-trips against `client-messages.golden.json` and `server-messages.golden.json` (adding
      `#[cfg_attr(test, derive(Deserialize))]` on `ThreadConfig` and `ServerMessage`).
    - Isolate main-to-worker transport under `src/worker/` (`src/worker/worker_api.ts` and
      `src/worker/worker_transport.ts`, aligned directly with Phase 2b's `core-worker` split) using
      real integer discriminant tags (`0..3`: `WORKER_INIT`, `WORKER_OVERLAY_RESIZE`,
      `WORKER_INDICATOR_SETTINGS`, and `WORKER_CLIENT_MESSAGE` wrapping
      `{ payload: ClientMessage }`, paired with `postClientMessage` typed against a structural
      `{ postMessage(message: WorkerMessage): void }` target) so worker tags minify to 1-byte
      integers and never collide with new Rust `ClientMessage` variants.

---

## 2. Practical Style Guides (`docs/style/`), Domain Proofs (`docs/proofs/`), & `AGENTS.md`

Keep specifications concise, domain-agnostic, and directly usable by engineers and coding
agents—reserving formal proof documents strictly for genuine mathematical, numerical, and
concurrency theorems:

```text
docs/
├── plans/                                 # Project roadmaps & unscheduled idea backlog
│   ├── roadmap.md                         # Sequenced 10-phase product & architecture roadmap
│   ├── style_roadmap.md                   # Active style, proof, & S0 verification migration
│   └── backlog.md                         # Unscheduled feature, UX, & agentic workflow ideas
├── style/                                 # 5 plain-English guides with inline rationales
│   ├── 01_architecture_and_strata.md      # S0->S1->S2 strata, Import Matrix, 3 SoC laws
│   ├── 02_testing_and_verification.md     # *_test siblings, host_packages, ULP/trace/mutants
│   ├── 03_rust.md                         # Rust 2024, 100-col/2-space, Stepdown, SIMD/SAFETY
│   ├── 04_typescript_html_css.md          # TS 7, #private, *_api.ts, Worker/DOM, CSS/ARIA
│   └── 05_python_and_tooling.md           # uv.lock, basedpyright All, pytest, NO_COLOR, CI
└── proofs/                                # Deductive domain & concurrency proofs (doc-ref)
    ├── math_01_ieee754_and_kernels.md     # ULP floor, exp zoom, FMA, open-mapping skipping
    └── concurrency_01_atomics_and_tiles.md # SafeImage Release/Acquire & YieldBudget progress
```

- **Plain-English Guides (`docs/style/01..05_*.md`):** State rules clearly with 1–2 sentence inline
  "Why" rationales, explicit anti-patterns, and `100`-column / `2`-space specimens (covering SIMD
  helper `#[inline]` vs. cross-boundary `#[target_feature]` rules, both `NaN`-safe bailout
  polarities, `drop(...)` / `let _unused` `#[must_use]` idioms, preferring `export type { Foo }` +
  module functions over TS `static` methods except for `private constructor()` or `#private` slot
  access, ARIA state synchronization with visual classes, `prefers-reduced-motion` /
  `prefers-reduced-transparency` / `forced-colors`, keyboard focus scoping, and CLI exit codes `0`
  ok / `1` failure / `2` usage error with real `NO_COLOR` & TTY detection).
- **Deductive Domain & Concurrency Proofs (`docs/proofs/`):** `math_01_ieee754_and_kernels.md`
  documents per-pixel IEEE-754 mantissa ULP floors and `MIN_POSITIVE` bounds, `NaN`-safe bailout
  comparisons, exponential zoom reversibility, exact dyadic non-FMA subsample offsets vs. AVX2+FMA /
  NEON scalar-FMA parity, host-`libm` transcendental ULP budgets, and holomorphic open-mapping
  preconditions for `FloodFill` / `MarianiSilver`, while `concurrency_01_atomics_and_tiles.md`
  proves `SafeImage` / `DirtyTileBatch` `Release`/`Acquire` happens-before ordering and
  `YieldBudget` monotonic progress guarantees _(extended by `math_02..04.md` in Phases 5–10)_.
- **Scannable, Single-Source Root `AGENTS.md` (`~6.5–8.0 KB`):** Short, 1-invariant-per-bullet
  architectural laws, hot-path rules, workflow gates, and counter-priors linking directly to
  `docs/style/01..05_*.md` and `.agents/skills/*`—omitting micro-syntax rules already enforced by
  deterministic linters, eliminating 4–5x rule duplication across governance files, and reflecting
  **only live enforced state on disk**.

---

## 3. Polyglot Toolchain, CI Hygiene, & Stratum `S0` Verifiers

### 3.1 Reproducible Toolchains, Fast Cross-OS `justfile`, & Supply-Chain Hygiene

- **Pinned Toolchains (`rust-toolchain.toml` + `mise.toml` + `mise.lock`) & Exact `X.Y.Z` 4-Way CI
  Parity:**
  - Pin an **exact Rust release semver** (`X.Y.Z`, never floating `"stable"`, with
    `wasm32-unknown-unknown` included in `targets`) in `rust-toolchain.toml` inherited automatically
    by `.github/actions/setup-rust` (changing `inputs.toolchain` `default` from `"stable"` to `""`)
    across both `ci.yaml` and `release.yaml`, alongside pinned `RUST_NIGHTLY_TOOLCHAIN` for
    `rustfmt` and `miri`.
  - Pin **exact `X.Y.Z` semver versions** and 4-OS SHA-256 digests (`linux-x64`, `linux-arm64`,
    `macos-arm64`, `windows-x64`) of daily host tools (`core:node` `26.x.y`, `core:python` `3.15.x`
    with `python.compile = false`, and `aqua:*` prebuilt binaries for `uv`, `just` `>= 1.57.0`,
    `cargo-deny`, and `cargo-nextest`) identically across `mise.toml` + `mise.lock`,
    `.github/ci.toml` (provisioning SHA-verified `astral-sh/setup-uv` and `taiki-e/install-action`
    `cargo-nextest`, and removing unused `[toolchains.python-base]`), and `release.yaml`, keeping
    `cargo-mutants` out of 4-OS `mise.lock` (since upstream lacks `linux-arm64` release binaries)
    and provisioning `cargo-mutants` via SHA-verified `taiki-e/install-action`. Document cross-OS
    `mise` bootstrap (including `%LOCALAPPDATA%\mise\shims` on Windows user `PATH` for
    non-interactive IDE/agent shells) in `README.md`, enforce exact 4-way version parity
    automatically, and mark emitted `*_api.ts` contracts `linguist-generated=true` alongside binary
    asset rules in `.gitattributes`.
- **Binary-Only Cross-OS `justfile` (`cmd.exe` on Windows, `just >= 1.57.0`, `uv run --locked`, &
  `.venv`-Safe `clean-all`):**
  - Replace `Makefile` with a root `justfile` (`just >= 1.57.0` for Windows `CommandExt::raw_arg`)
    using **strictly single-command-per-line unquoted binary names with double-quoted glob/config
    arguments** (zero shell builtins, redirection, single-quoted globs, quoted leading binary names
    that trigger `cmd.exe /d /c` Rule 2 quote stripping, or forward-slash `target/release/...`
    executable paths—using `cargo run` for `run-server-release`,
    `[windows] set shell := ["cmd.exe", "/d", "/c"]` so Windows recipes spawn in `~3–5 ms`,
    `[env(...)]` recipe attributes parity-checked against `.github/ci.toml` via
    `just --dump --dump-format json`, `uv run --locked` for Python checks, and a `tools/ci/` cleanup
    helper that re-executes via `sys._base_executable` whenever invoked from an active `.venv` on
    Windows so `clean-all` never hits `[WinError 5]` executable self-locks), exposing
    `just install`, `just clean` (preserving `tools/repo_lint/target/`), `just clean-all`,
    `just check-fast`, `just check-s0`, `just check-thresholds`, `just check`, `just check-deep`,
    `just check-mutants`, `just check-embed`, `just fix`, `just metrics`, `just run-server-dev`, and
    `just run-server-release`.
- **Rust (`Cargo.toml`, `.clippy.toml`, `deny.toml`, `.config/nextest.toml`,
  `.cargo/mutants.toml`):**
  - Set `[profile.release] panic = "abort"` and add `[profile.release-symbols]`
    (`inherits = "release"`, `strip = "none"`); swap `unused_results` for
    `clippy::must_use_candidate` + `clippy::let_underscore_must_use` + `rustc`
    `let_underscore_drop`; enable `unreachable_pub` (with `redundant_pub_crate = "allow"`),
    `allow_attributes_without_reason`, `lossy_float_literal`, `rest_pat_in_fully_bound_structs`,
    `mutex_atomic`, `rc_mutex`, `wildcard_enum_match_arm`, `exit`, and crate-root
    `#![warn(clippy::print_stdout, clippy::print_stderr)]` inner attributes on library crates (plus
    module-scoped `arithmetic_side_effects` on untrusted decoders); ban `HashMap` and `HashSet` in
    `.clippy.toml` (`[[disallowed-types]]` / `[[disallowed-methods]]` TOML 1.0 tables); and run
    dual-lockfile `cargo-deny` (`multiple-versions = "deny"` on `S1` with `[bans].skip` synced to
    `.clippy.toml` `allowed-duplicate-crates`; `multiple-versions = "allow"` on `S0`
    `tools/repo_lint`).
- **TypeScript, HTML, & CSS (`tsconfig*.json`, `.oxlintrc.json`, `.stylelintrc.json`,
  `knip.json`):**
  - Keep `erasableSyntaxOnly: true` and enable `declaration: true` + `isolatedDeclarations: true`
    under `noEmit: true` on TypeScript 7 (`tsc -b`), isolating `src/worker/` via
    `tsconfig.worker.json` (`"rootDir": "./src"`, `"lib": ["WebWorker", "ESNext"]`) without `DOM`
    types; enable all 12 type-aware `typescript/no-unsafe-*` rules (isolating zero-cost boundary
    casts to `src/worker/worker_transport.ts`), `typescript/no-extraneous-class`, and
    `unicorn/filename-case` `"snakeCase"`; add `knip.json`
    (`"ignoreExportsUsedInFile": { "interface": true, "type": true }` for `isolatedDeclarations`
    helper/variant exports) and `fast-check`; swap `project/no-js-files` +
    `project/mangling-underscore` (and move `static` checks out of `project/identifier-case`) for
    `project/pure-api-contract` (accepting inline `ImportSpecifier.importKind === "type"` and
    preserving typed `postMessage` payload checks) and `project/class-encapsulation` (`#private`,
    all `PropertyDefinition`s above `constructor()` in `readonly`-first order, exempting
    `private constructor()`, and banning `static` fields and `static {}` blocks while allowing
    `static` methods on stateful classes); and add `--z-*` stacking tokens plus
    `prefers-reduced-transparency` (overriding `--color-bg: var(--color-bg-base)` and
    `backdrop-filter: none` directly without `!important`) and `forced-colors` rules in `style.css`.
- **Python (`pyproject.toml`, `uv.lock`, `.ruff.toml`):**
  - Replace `requirements-dev.txt` and dual `pyrightconfig.json` files with `pyproject.toml`
    (`requires-python = ">=3.15"`, single-run `basedpyright` `"pythonPlatform": "All"` + `reportAny`
    across 100% of production and `*_test.py` files with explicit `executionEnvironments` roots, and
    `[tool.pytest.ini_options]` setting explicit `testpaths` including `.agents/skills/...`,
    `norecursedirs` omitting blanket `.*`, `addopts = ["--import-mode=importlib"]`, `pythonpath`
    roots, `0`-line `tools/__init__.py`, and removing
    `.agents/skills/{git-workflow,socratic-qa}/scripts/__init__.py`) and `uv.lock` (`ruff`, `rumdl`,
    `tombi`, `zizmor`, `basedpyright`, `pytest`, `Hypothesis`), updating `.ruff.toml` to ignore
    `D100..D107` (keeping `D2*`/`D3*`/`D4*` style checks active when docstrings exist, matching
    Six-Rung Rung 4), keep `S607` globally enforced across production code via `CWD`-excluding
    `PATH` executable resolution (`0` production `S607` ignores), scope `S603` `per-file-ignores`
    strictly to the 8 Imperative-Shell subprocess boundary modules, and allow `PLR2004`/`S101`/
    `S603`/`S607` on `["**/*_test.py", "**/*test_support.py"]` (`PLR2004`/`S101` on
    `"**/conftest.py"`) with zero `# noqa`.

### 3.2 `S0` Static Verifier Modules (`tools/repo_lint/` + `project.toml` + `repo_lint.toml` + `tools/py_repo_lint/`)

Standalone `#![forbid(unsafe_code)]` Rust binary (`100%` `crates.io` deps: `syn`, `oxc_parser`,
`toml`, `pulldown-cmark`, and cross-OS PE/ELF/Mach-O/Wasm symbol inspection; subprocess-free on
`check` and `emit-contracts`, invoking `git` in `check-thresholds` and `metrics`; structured
`--format=agent-jsonl` on `stdout` and `NO_COLOR`/TTY-aware diagnostics on `stderr`), paired with
Python 3.15's standard-library `ast` in `tools/py_repo_lint/` (sharing `project.toml` +
`repo_lint.toml` + `repo_lint_baseline.json` and emitting the identical `--format=agent-jsonl`
`stdout` / `NO_COLOR`-aware `stderr` schema) for Python outline/suppression AST verification and
`review-loop` Stage-0 Python signature/constant extraction:

1. **`topology.rs` — Strata, Acyclic Module Graphs, Co-Located Test Gate, Stem Bounds, & Toolchain
   Parity:**
   - Enforces the `S0`/`S1`/`S2` Import Isolation Matrix, zero intra-crate Rust `mod` cycles
     (resolving AST module paths and treating `#[cfg(test)]` test modules as leaf sinks), `S1`
     zero-dependency crate bounds (inspecting `[dependencies]` and `[build-dependencies]`, allowing
     `[dev-dependencies]`) and npm bounds, universal `snake_case` code filenames and allowed
     extensions, `<= 12` logical stems on general module directories (allowing `0`-file parent
     folders while banning empty directories and exempting registered peer-family/plugin folders),
     `utils`/`common`/`helpers`/`shared` hub and `index.ts` barrel bans (`plugin.ts` on custom
     linters), **co-located `*_test` sibling presence** (recognizing macro-generated Rust kernels,
     parent-module suites, and declarative `project.toml` / `repo_lint.toml` shell-entrypoint and
     `S2` smoke-test exemptions), single `tests/it/main.rs` integration roots, production test
     exclusions, exact `X.Y.Z` 4-way toolchain/lint config parity (`mise.toml`,
     `rust-toolchain.toml`, `.github/ci.toml`, `release.yaml`), `AGENTS.md` byte ceiling, and valid
     Markdown links across `AGENTS.md`, `README.md`, `docs/**`, and `.agents/**`.
2. **`outline.rs` (`outline/{rust,ts}.rs` & `tools/py_repo_lint/check.py`) — TDZ-Aware Public-First,
   Same-Tier Call-DAG Stepdown, Fence Widths, & Anchors:**
   - Enforces top module/import bands (requiring `crate::`/`self::`/`super::` on intra-crate Rust
     `use` paths), alphabetical `#[derive(...)]`, module-load / TDZ-aware Public-First (**3-tier
     `pub > pub(crate)/pub(super) > private` across both free functions and `impl` methods** in
     Rust, stopping TS/Python TDZ walks at nested function/method/arrow boundaries) and
     same-visibility-tier, same-receiver (`self.*`/`Self::*`/`this.#*`/`this.*`) Per-Block Call-DAG
     Stepdown (condensing mutual recursion via Tarjan SCCs, permitting co-located types/`impl`s, and
     keeping `#[cfg(test)]` methods and tail test/`__main__` blocks at the bottom), `<= 100`-column
     fenced code blocks in `docs/**`, verified `doc-ref:` anchors into `docs/proofs/`, and
     AST-verified `[Symbol]` references whenever module headers exist.
3. **`hygiene.rs`, `thresholds.rs`, & `symbols.rs` — Test-Block, Hermetic-Test, Zero-Suppression,
   Threshold, & Cross-Arch Zero-`libm::fma` Gates:**
   - Bans inline `#[cfg(test)] mod tests { ... }` bodies in production `.rs` files, redundant
     `fn test_*` prefixes on Rust tests, duplicate `#[path]` test-support mounts, non-hermetic
     network/sleep imports in library tests outside `host_packages`, ASCII divider banners,
     untracked `TODO`/`FIXME` comments, homogeneous positional return tuples on internal TypeScript
     helpers (inspecting `TSTupleType` recursively inside union/readonly return types), and naked
     non-Rust suppressions outside `.txtar`/string specimens, TS test fakes,
     `src/worker/worker_transport.ts`, and the declarative Python boundary decoders; implements
     **`repo_lint check-thresholds --base <ref>`** (`thresholds.rs`) and cross-OS / cross-arch
     **`repo_lint check-symbols`** (`symbols.rs`, inspecting Windows PE `.idata` `imports()`,
     ELF/Mach-O `dynamic_symbols()`/`.symtab`, and unstripped `wasm32-unknown-unknown`
     `fractal_engine` symbols for exact C/libm/`compiler_builtins` `fma`/`fmaf` names without false
     positives on internal `*fma*` kernel identifiers).
4. **`contracts.rs` (`emit-contracts`) — Declarative `syn` Rust `#[serde]` + `pub const` ->
   TypeScript `*_api.ts`:**
   - Emits deterministic LF-only deep-`readonly` exported `*_api.ts` contracts
     (`src/protocol_api.ts`, `src/worker/frame_api.ts`) from explicit `project.toml` `[[contracts]]`
     source paths, root DTO type names, and `const` names on `just fix` and verifies zero drift in
     `just check` (preserving private `ClientMessage` in `wire.rs` and library `pub const` frame
     word strides in `fractal_state::wire`), stripping `Message`/`Descriptor` suffixes when
     prefixing variant interfaces, supporting externally tagged unit-only string enums and
     `u64`/`usize` `const`s `<= 2^53 - 1`, and rejecting `#[serde(flatten)]`, `#[serde(untagged)]`,
     unrecognized `#[serde]` attributes, multi-word (`_`) fields lacking camelCase mapping,
     `64`-bit/`usize` integer DTO fields, `const` values `> 2^53 - 1`, and `Option<T>` fields
     missing `skip_serializing_if`.
5. **`metrics.rs` (`just metrics`) & `digest` — Non-Blocking Telemetry & Unified `S0` AST Surface
   Extraction:**
   - Reports cross-language Git co-change pairs lacking static imports, commit locality, directory
     stem counts, module public-vs-private surface ratios, active `#[expect]` /
     `allowed_suppression_paths` inventory, and minified UI `.js`/`.css` bundle byte sizes, and
     exposes unified `S0` AST surface, import, constant, governance, and Markdown digest extraction
     (`syn`, `oxc_parser`, `pulldown-cmark`, `toml`, and `tools/py_repo_lint/` Python `ast` +
     `tokenize`) consumed directly by `review-loop`.

---

## 4. Sequenced 3-Milestone Implementation Plan

Every commit across Milestones SG-1 through SG-3 stays independently green under `just fix` and
`just check` (plus `just check-deep` when touching `crates/`), updating `AGENTS.md`, `checklist.md`,
`.agents/review_overlay.md`, and `.agents/skills/*` strictly in lockstep with live enforced changes
on disk.

### Milestone SG-1 — Polyglot Toolchain, Fast `justfile`, `uv.lock`, `knip.json`, & `cargo-nextest`

- [x] **Provision exact-pinned toolchains (`rust-toolchain.toml`, `mise.toml` + 4-OS `mise.lock`),
      `knip.json`, & `justfile`:**
  - Pin exact `X.Y.Z` Rust semver + `wasm32-unknown-unknown` in `rust-toolchain.toml` (updating
    `.github/actions/setup-rust` `toolchain` `default: ""` so `ci.yaml` and `release.yaml` inherit
    it automatically), add exact-pinned 4-OS prebuilt `mise.toml` + `mise.lock` (`node`, `python`,
    `uv`, `just >= 1.57.0`, `cargo-deny`, `cargo-nextest`, synced identically across
    `.github/ci.toml`—with `astral-sh/setup-uv` and `taiki-e` `cargo-nextest`—and `release.yaml`),
    add `knip.json` (`"ignoreExportsUsedInFile": { "interface": true, "type": true }`), extend
    `.gitattributes` with binary asset rules, and sync `.gitignore` and `.htmlvalidateignore` in
    lockstep (`.pytest_cache/`, `.hypothesis/`, removing `.cargo-tools/`).
  - Replace `Makefile` with the binary-only `justfile` (unquoted binary names + double-quoted
    glob/config arguments under `cmd.exe /d /c` on Windows, `cargo run` for `run-server-release`,
    `uv run --locked`, a `tools/ci/` cleanup helper re-executing via `sys._base_executable` on
    Windows when invoked inside `.venv`, `fetch_depth` support in `JobSpec` /
    `tools/ci/generator.py`, and `just --dump` + exact `X.Y.Z` 4-way parity checks in `tools/ci/`).
- [x] **Migrate Python to `uv.lock` + `"All"` `basedpyright` (`reportAny`) + `pytest`/`Hypothesis`,
      implement `NO_COLOR`, & wire `cargo-nextest`:**
  - Replace `requirements-dev.txt` and dual `pyrightconfig.json` files with `pyproject.toml`
    (`[tool.pytest.ini_options]` configuring explicit `testpaths` including `.agents/skills/...`,
    `norecursedirs` without `.*`, `addopts = ["--import-mode=importlib"]`, `pythonpath` roots,
    `0`-line `tools/__init__.py`, and removing
    `.agents/skills/{git-workflow,socratic-qa}/scripts/__init__.py`) + `uv.lock`; update
    `.ruff.toml` to ignore `D100..D107` (keeping `D2*`/`D3*`/`D4*` active), keep `S607` globally
    enforced across production code via `CWD`-excluding `PATH` executable resolution (`0` production
    `S607` ignores), scope `S603` `per-file-ignores` strictly to the 7 Imperative-Shell subprocess
    boundary modules, and allow `PLR2004`/`S101` (+ `S603`/`S607`) on `*_test.py` /
    `*test_support.py` / `conftest.py` (retiring all `# noqa` comments); route JSON/TOML decode
    sites through the declarative boundary decoders (`tools/ci/`, `review_loop/`, and standalone
    `python -S` hook scripts under `.agents/skills/{git-workflow,socratic-qa}/scripts/`) and type
    Win32 `ctypes` `Protocol` callables (zero `ctypes.POINTER`), typed `argparse.Namespace`
    subclasses, and `pytest.MonkeyPatch` + `Protocol` fakes so `reportAny` passes across 100% of
    production and `*_test.py` files; implement real `NO_COLOR`/TTY checks and `0`/`1`/`2` CLI exit
    codes; split Python suites into per-module co-located `pytest` `<stem>_test.py` siblings
    (syncing `.cspell.json` and `review_loop/git_diff.py` lockfile/test sorting +
    `review_loop/rubric.py` tool paths); add `.config/nextest.toml` (`2 s` slow-timeout + static
    `[env]` isolation) and `cargo test --doc --locked`; remove unused `[toolchains.python-base]` in
    `.github/ci.toml`; and sync `.vscode/{extensions,settings}.json`, `README.md` (including Windows
    `%LOCALAPPDATA%\mise\shims` `PATH` bootstrap), `AGENTS.md`, `checklist.md`, and
    `.agents/skills/*`.

### Milestone SG-2 — Standalone `100`-Col PR (`SG-2a`), `docs/{style,proofs}`, & `tools/repo_lint` (`SG-2b`..`SG-2d`)

- [x] **`SG-2a` — Land standalone `100`-column formatting PR immediately ahead of `docs/` &
      `tools/repo_lint`:**
  - Pre-split any oversized test functions and expand `> 100`-column TOML inline tables
    (`.clippy.toml` `[[disallowed-methods]]`, `.github/ci.toml` `[toolchains.*.with]`), update
    `.editorconfig`, `.rustfmt.toml` (`max_width` and `comment_width`), `.oxfmtrc.json`
    (`"printWidth": 100`, `"embeddedLanguageFormatting": "off"`), `.ruff.toml`, `.tombi.toml`
    (`toml-version = "v1.0.0"`, `line-width = 100`), and `.rumdl.toml` (`[MD013] line-length = 100`,
    `tables = false`) to `100` columns (`2` spaces everywhere), land as a standalone formatting PR
    so its formatting commit SHA on `main` (`fd7283dfabb45aebd443c93b17400c0ea5e8c804`) is pure
    formatting, and record that SHA in `.git-blame-ignore-revs`—preventing `oxfmt`/`rustfmt`
    double-rewrapping across `SG-2b`.
- [x] **`SG-2b` — Author `docs/style/01..05_*.md` & `docs/proofs/{math_01,concurrency_01}`, and
      implement `tools/repo_lint` & `tools/py_repo_lint`:**
  - Write the 5 plain-English `100`-column / `2`-space style guides (`01_architecture_and_strata.md`
    through `05_python_and_tooling.md`) alongside `docs/proofs/math_01_ieee754_and_kernels.md` and
    `docs/proofs/concurrency_01_atomics_and_tiles.md` directly at `100` columns, and wire path
    routing in `review_loop/rubric.py`.
  - Add `[workspace] exclude = ["tools/repo_lint"]`, configure CI `rust-cache` for
    `tools/repo_lint/target/` plus `.vscode/settings.json` `linkedProjects` and `CLIPPY_CONF_DIR`,
    author `repo_lint.toml` (declarative contract files/types/consts, peer-family roots,
    shell-entrypoint and `S2` smoke exemptions, `src/worker/worker_transport.ts`, and the
    declarative Python decoder paths), and build `tools/repo_lint` (`topology.rs`, `outline.rs` +
    `outline/{rust,ts}.rs`, `hygiene.rs`, `thresholds.rs` `check-thresholds`, `symbols.rs`
    `check-symbols`, `contracts.rs` `emit-contracts`, `metrics.rs`, `digest.rs`,
    `--format=agent-jsonl`, `.txtar` specimens, and temporary `repo_lint_baseline.json` solely for
    pre-SG-3 items) alongside `tools/py_repo_lint` (`check.py` + `digest.py`, sharing
    `repo_lint.toml` and `--format=agent-jsonl`).
  - Wire `just check-s0` and `just metrics`, dual-lockfile `cargo-deny` (syncing `S1` `deny.toml`
    `[bans].skip` with `.clippy.toml` `allowed-duplicate-crates`), and PR `check-thresholds`
    (`fetch_depth = 0`) in `.github/ci.toml`; retire `tools/ci/agents_md.py` (unifying
    `review_loop/static_checks.py`) and `project/no-js-files`; consolidate `review-loop` Stage-0
    structural/governance digest extraction (including Python `ast` + `tokenize`) into `S0`
    (`tools/repo_lint` + `tools/py_repo_lint`) and retire the remaining extant source, Markdown,
    config, and diff-parsing regexes across `tools/**` and `.agents/skills/**` in favor of `S0` AST
    parsers (`syn`, `oxc_parser`, `pulldown-cmark`, `toml`, `just --dump`, and Python `ast` +
    `tokenize`) and deterministic token predicates; author
    `.agents/skills/dependency-upkeep/SKILL.md` (codifying on-demand `>= 7`-day release-age cooldown
    bumps, 4-way `mise.toml`/`ci.toml`/`release.yaml` semver sync, `channel-rust-nightly.toml` 4-OS
    `rustfmt` + `miri` verification, and `S0` tooling vs. `S1` runtime crate PR separation); and
    sync existing skills.
- [x] **`SG-2c` — Redesign `S2 <-> S3` Socratic alignment protocol (`socratic-qa`, `single_axis.py`,
      `ask_guard.py`, & `review-loop`):**
  - Replace single-mode radio-modal compression across `.agents/skills/socratic-qa/SKILL.md`,
    narrow-waist callers (`AGENTS.md` §5, `git-workflow/SKILL.md`, `review-loop/SKILL.md`), and
    `review_loop/arbiter.py` with an `S0`-grounded single-axis alignment protocol + isolated
    Antigravity Host Adapter so `S0`, `S1`, and `S2` converge on `S3` architectural understanding
    without Goodhart brevity proxies or noisy round-trip ceremony:
    1. **Concise `Phase 0` Summary & Focused `SPEC_CONFLICT` Halts:** Separate verified `S0`
       empirical ground truth from `S3` architectural value trade-offs; summarize auto-applied
       `S0..S2`-dominated mechanical fixes in `1` concise aggregate sentence (calling out only
       non-obvious behavioral/contract changes); pause modal-free strictly on unresolvable
       `SPEC_CONFLICT`s or open exploratory user questions; and present symmetric upsides and
       downsides across distinct candidates (distinguishing `S1` zero-bloat runtime from `S0`/`S2`
       reusable in-house subsystems).
    2. **Auto-Opened Decision Briefings & Shared `single_axis.py` Enforcement (`ask_question`,
       `single_axis.py`, `ask_guard.py`, & `arbiter.py`):** Print each dialog's focused mechanics,
       symmetric pros/cons, and `(Recommended)` sacrifice directly above that `ask_question` call
       and auto-open Decision 1's dialog immediately; centralize pure decidable single-axis
       structural bounds in `.agents/skills/socratic-qa/scripts/single_axis.py` (shared directly by
       `ask_guard.py` and `review_loop/arbiter.py`); normalize `ARBITER_SCHEMA` to unified
       `options[{label, mechanics, pros, cons}]` records; isolate `review-loop` execution behind
       `host_bridge.py` (`uv run --locked` Python `3.15+`); and retire `"py-call-stepdown"` baseline
       waivers on `ask_guard.py` and `arbiter.py`.
- [x] **`SG-2d` — Generalize repo-agnostic `S0` Declarative Target-DAG, Stage-0 `S0` barrier, &
      portable monorepo kernel:**
  - Split root `project.toml` (`[project]`, `[topology]` with external-only `s1_crate_allowed_deps`,
    single-authority `100%` tracked-file `[[targets]]` Target-DAG with `exclude_paths`,
    `artifact_deps`, `target-dag-unowned`, and Cargo/Python edge verification, `[[contracts]]`,
    `[launcher]`, `[release]`, `[review]`) from a `100%`-portable zero-project-path
    `repo_lint.toml`, and replace flat language-sweep CI globs and `cargo run` invocations inside
    `pytest` with reverse-dependency Target-DAG change detection, static per-OS unrolled CI lanes
    (`<id>`, `<id>-windows`, `<id>-macos`) behind Stage-0 `S0` self-verification barriers, and
    `setup-repo-lint` / `REPO_LINT_BIN` prebuilt binary handoff (`0` toolchains on
    `check-thresholds`; `0` Rust toolchain on `check-tests-python`).
  - Deduplicate shared Tarjan Call-DAG Stepdown graph condensation in
    `tools/repo_lint/src/outline/stepdown.rs`, extract `.agents/review_overlay.md` from a `100%`
    repo-agnostic `.agents/skills/review-loop/references/checklist.md`, and enforce
    `project-portability` (`banned_project_identifiers = ["fractal"]`) across `100%` of `tools/**`,
    `repo_lint.toml`, and the 6 portable `.agents/skills/*` so the verification and workflow kernel
    drops cleanly into sibling repositories.

### Milestone SG-3 — TypeScript/Contracts Overhaul PR (`SG-3a`) & Rust/Oracles/Mutants Overhaul PR (`SG-3b`)

- [ ] **`SG-3a` — Migrate TypeScript/CSS to `#private`, symmetric `emit-contracts`,
      `worker/worker_api.ts`, 12-rule `no-unsafe-*`, `WebWorker` `lib`, & `snake_case` stems:**
  - Narrow wire thread counts to `u32` DTOs -> `NonZeroU32` domain commands (`RenderConfig` storing
    `NonZeroU32`), nest `ClientMessage::FractalSettings` symmetrically with `ServerMessage::Init`,
    expose `pub` wire and frame word-stride constants in `fractal_state::wire` (keeping
    `ClientMessage` private in `wire.rs`), and activate `emit-contracts` (`src/protocol_api.ts` and
    `src/worker/frame_api.ts`, marked `linguist-generated=true`) + `server-messages.golden.json` +
    integer-tagged (`0..3`) `src/worker/worker_api.ts` envelope & `src/worker/worker_transport.ts`
    (`postClientMessage` + isolated boundary narrowing, deleting all 9 hand-copied TS constants).
  - Switch `vite.config.ts` to `ecma: 2022` without `mangle.properties`, convert classes to
    `#private` with all `PropertyDefinition`s above `constructor()` in `readonly`-first order and
    strip trailing `_` across public members, interfaces, and objects (updating
    `bundle_smoke_test.ts` for `#private` minification, `"client-"` worker chunk prefix, and
    `WORKER_CLIENT_MESSAGE` golden wrapping), isolate `src/worker/` via `tsconfig.worker.json`
    (`WebWorker` + `ESNext` `lib`, syncing `.github/ci.toml`), enable `declaration` +
    `isolatedDeclarations` + all 12 `typescript/no-unsafe-*` rules +
    `typescript/no-extraneous-class` + `unicorn/filename-case` `"snakeCase"` +
    `project/pure-api-contract` + `project/class-encapsulation` (exempting `private constructor()`
    and moving `static` checks out of `project/identifier-case`) + `project/safe-url-sink`
    (enforcing allowlisted `http:`/`https:`/`blob:` URL validation before `.href`/`.src`/
    `window.open`/`location` sinks), type `tools/linters/oxlint/` with closed ESTree unions and
    rename `index.ts` -> `plugin.ts`, split `settings/ui.utils.ts` into `control_math.ts` +
    `controls_dom.ts` and `ast.utils.ts` into `ast_queries.ts` (adding `assert_test.ts`,
    `worker_transport_test.ts`, `controls_dom_test.ts`, and `ast_queries_test.ts` while deferring
    the 5 `mount*Settings` container-parameter refactors to Phase 2b's `AppStateSnapshot`), wire
    `AbortController` + fail-fast `instanceof ArrayBuffer` + `options.find` `<select>` checks +
    `--z-*` / `prefers-reduced-transparency` (`--color-bg`) / `forced-colors` CSS rules, rename TS
    files to `snake_case` + `*_test.ts` (syncing `release.yaml`, `tsconfig*.json`, `project.toml`,
    and `.agents/review_overlay.md` `*_api.ts`), and bring TS & Python modules into Stepdown and
    Six-Rung comment compliance.
- [ ] **`SG-3b` — Harden Rust crates (`HashMap` ban, `wasm32`, `panic = "abort"`, cross-arch
      `check-symbols`, `must_use`, acyclic `fractals`, Stepdown), extract `*_test.rs` siblings, add
      Tier-2 & `check-mutants` gates, & retire `docs/plans/style_roadmap.md`:**
  - Enable `.clippy.toml` `[[disallowed-types]]` `HashMap`/`HashSet` bans, Tier-1 pure-crate
    `wasm32-unknown-unknown` library Clippy checks, `[profile.release] panic = "abort"`,
    `[profile.release-symbols]`, and Tier-2 `repo_lint check-symbols` (native PE `.idata` / ELF /
    Mach-O + unstripped `wasm32-unknown-unknown` `fractal_engine`); break all 4 `fractals`
    intra-crate `mod` cycles cleanly (`fractals/model.rs` owning `Fractal`, `Julia`, and
    `INTERRUPT_POLL_INTERVAL`, imported directly from `super::model` / `crate::fractals::model`,
    plus `fractals/simd/lanes.rs` for `record_lanes`); rename `Palette::get_color` ->
    `Palette::color`; filter relative/`.` `PATH` entries in Linux/WSL `server/browser.rs`
    `open_browser`; add `Send + Sync` (`DirtyTileBatch: Send`) witnesses, checked decoder
    arithmetic, acyclic `server/session.rs` (+ `session_test.rs`) extraction, and `#[must_use]` on
    RAII guards alongside `must_use_candidate` + `let_underscore_{must_use,drop}` +
    `unreachable_pub` (`redundant_pub_crate = "allow"`) + `wildcard_enum_match_arm` + `exit` +
    crate-root `#![warn(clippy::print_stdout, clippy::print_stderr)]` on library crates.
  - Apply `crate::`/`self::`/`super::` imports, alphabetical `#[derive]`, drop-safe lifecycle
    fields, 3-tier Public-First + same-visibility-tier, same-receiver Call-DAG Stepdown, concise
    `//!` headers, `doc-ref:` proof links, and bulleted `// SAFETY:` proofs; extract
    `<stem>_test.rs` siblings (preserving `#![forbid(unsafe_code)]` on `fractals_test.rs` and
    `simd_test.rs`, covering `render/viewport.rs`, `render/task/grid.rs`,
    `render/task/mariani_silver.rs`, and `server/session.rs`, stripping `test_` prefixes and 1-word
    filler `.expect()` test ceremony under `allow-unwrap-in-tests = true`, and consolidating
    `tests/it/main.rs` with `#[cfg(feature = "deep-tests")]` submodule gating after removing
    `[[test]] name = "deep_oracles"` from `fractal_engine/Cargo.toml`); delete
    `repo_lint_baseline.json`; add `proptest >= 1.9`
    (`default-features = false, features = ["std"]`) / `fast-check` / `Hypothesis` stateful trace,
    parser-totality, and metamorphic suites plus dedicated `just check-mutants`
    (`.cargo/mutants.toml` with `gitignore = true` and PR CI `fetch_depth = 0`); update `AGENTS.md`,
    `checklist.md`, `.agents/review_overlay.md`, `.agents/skills/*`, `docs/plans/roadmap.md`, and
    `README.md`; and delete standalone `docs/plans/style_roadmap.md`.
