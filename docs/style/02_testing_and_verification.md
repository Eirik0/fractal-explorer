# Testing, Co-Located Siblings, & Three-Tier Verification

This guide defines how unit, property, integration, release-oracle, and mutation tests are named,
isolated, and executed across Rust, TypeScript, and Python.

## 1. Code–Specimen Separation & Co-Located `*_test` Gate

- **Code–Specimen Separation Law:** Executable tests live in formatted, linted `*_test.{rs,ts,py}`
  siblings (with shared test doubles and fixtures in `testing/` subdirectories using pure domain
  nouns; generic `support`/`helper`/`util` stems are banned under `banned-hub-stem`). Malformed or
  negative linter specimens live strictly inside inline string literals or inert `.txtar`
  archives—never as loose source files visible to compilers or formatters.
  - _Why:_ Loose broken source files require fragile ignore globs across every formatter, type
    checker, and IDE language server.
- **Universal `snake_case` Stems & Declarative Test Presence:**
  - Standard source files across Rust, TypeScript, and Python use `snake_case` stems (carving out
    tool entrypoints such as `__init__.py`, `__main__.py`, `*.config.ts`, `*.d.ts`, `*.golden.json`,
    and `.wgsl` shaders). Drop folder-redundant suffixes (`settings/color.ts`,
    `lang/ts/identifier_case.rs`), reserving suffixes for capability boundaries (`*_api.ts`,
    `*_dom.ts`, `*_test.*`) and ungrouped role modules (`mouse_controller.ts`,
    `frame_presenter.ts`).
  - Keep single-file narrow spies unexported inside `<stem>_test.*`. When a single module's test
    needs a separate helper file or multiple test shards, promote `<stem>_test.*` to `<stem>_test/`
    with helpers under `<stem>_test/testing/<noun>.*` (`duplicate-test-layout`,
    `test-helper-in-testing-dir`); place helpers shared across `>= 2` sibling test owners under
    their Least Common Ancestor `testing/<noun>.*`, and place package-level black-box or bundle
    smoke suites under `<package>/tests/<topic>/` (with helpers under
    `<package>/tests/<topic>/testing/`). Keep every `testing/` directory 1-level flat
    (`testing-dir-flat`: `<noun>.*` helpers plus optional direct `<noun>_test.*` siblings, splitting
    oversized helpers into finer domain nouns rather than nested `<helper>_test/` or `testing/`
    subdirectories), enforce standard outline, Stepdown, and function-length rules on
    `testing/<noun>.*` modules without shared module-global mutable state, fail loudly on
    unsupported fake inputs, and pair stateful fakes or parsers with direct literal `<noun>_test.*`
    or shared contract tests.
  - Every production `.rs`, `.ts`, or `.py` file declaring at least one executable function, method,
    or kernel-generating macro (excluding trait signatures, pure re-export facades, and `0`-function
    type/constant contracts) must have a co-located `<stem>_test.*` sibling, a `<stem>_test/`
    multi-file test directory (when a test suite grows toward the `800`-line `file-budget`), an
    owning parent-module test suite (such as `simd_test.rs` covering `simd/{avx2_fma,neon}.rs`), or
    a declarative `shell_entrypoints` listing in `tarski.toml` / `project.toml` (with stale entries
    flagged by `stale-shell-entrypoint` once a covering test exists or the file is missing or
    non-executable).
  - Every `<stem>_test.*` sibling or `<stem>_test/` directory must match an existing `<stem>.*`
    without counting `<stem>_test/` against the parent directory's `12`-stem ceiling (while
    package-level suites live under `<package>/tests/`). Never scatter `@covered-by` path pragmas in
    production source comments.

## 2. Per-Language Test Conventions

- **Rust (`crates/**`, `tools/tarski/**`):**
  - Production `.rs` files contain **zero** inline `#[cfg(test)] mod tests { ... }` bodies; mount
    the co-located sibling as the final item of the file:

    ```rust
    #[cfg(test)]
    #[path = "cartesian_space_test.rs"]
    mod tests;
    ```

  - Name `#[test]` functions as `<subject>_<behavior>` propositions without a redundant `test_`
    prefix (for example, `fn zoom_preserves_anchor_within_two_ulps()`).

  - Never mount a shared `testing/*.rs` file twice via duplicate `#[path]` attributes across
    modules; expose crate-internal test fixtures through a single `#[cfg(test)] mod testing;` root.

  - `.clippy.toml` enables `allow-unwrap-in-tests = true` (while keeping `unwrap_used` denied across
    all `S0` and `S1` production targets): use `.unwrap()` or `?` for routine test setup rather than
    inventing 1-word filler `.expect("ok")` strings, reserving `.expect("...")` in tests for loops
    or multi-step assertions where extra context clarifies failures.
- **TypeScript (`fractal-explorer-ui/`):**
  - Execute co-located `<stem>_test.ts` siblings natively on Node 26 (`node --test`) using
    `void describe(...)` and `void it(...)`, paired with bounded `fast-check` property suites.
  - Exclude `*_test.ts`, `*_test/**`, and `**/testing/**` from production `tsconfig` compilation,
    `knip.json` `!` production project globs (`prod-test-exclusion`), Vite bundles, and `RustEmbed`
    assets.
- **Python (`tools/`, `.agents/skills/*/scripts/`):**
  - Execute co-located `<stem>_test.py` siblings in parallel via
    `uv run --locked pytest -n auto --maxprocesses=8 --dist worksteal` (`--import-mode=importlib`,
    `cache_dir = ".cache/pytest"`), using `def test_*` functions, `_`-prefixed helpers, `Protocol`
    fakes and `pytest.MonkeyPatch` (passing `basedpyright` `reportAny = "error"` with zero
    `# noqa`), `tmp_path`, and `Hypothesis` `@given` properties (never combining function-scoped
    fixtures like `tmp_path` with `@given`). Keep all Tier-1 property tests across Rust
    (`ProptestConfig::with_cases(1..=64)`), TypeScript (`{ numRuns: 1..200 }`), and Python
    (`@settings(max_examples=1..60)`) explicitly bounded (`prop-case-bound`), free of
    `.proptest-regressions` / `.hypothesis` disk state (`database=None` in `conftest.py`), and
    grouped in a contiguous trailing band after deterministic unit tests (`test-prop-tail-band`).

## 3. Host Encapsulation, Hermeticity, & Numerical Tolerances

- **Preserving `[[bin]]` Host Encapsulation & `host_packages`:**
  - `fractal_server` remains `[[bin]]`-only (`src/main.rs` + `*_test.rs`) so `AppState` stays
    private and `RustEmbed` compiles once.
  - Library crates enforce strict `0`-socket, `0`-sleep hermeticity (`std::net`, `tokio::net`,
    `thread::sleep`, and `tokio::time::sleep` are banned in library tests). Only packages listed
    under `host_packages` in `project.toml` (`crates/fractal_server`) may bind ephemeral
    `127.0.0.1:0` loopback sockets, using explicit injected temp directories and bounded
    deadline-polled waits (`< 2.0 s`).
  - Consolidate black-box library integration and release-oracle suites into a single binary root
    per crate (`crates/<crate>/tests/it/main.rs`), gating heavy release-only numerical sweeps behind
    `#[cfg(feature = "deep-tests")]` so debug runs compile one test binary and finish well under
    `2.0 s`.
- **Two-Regime Floating-Point Parity:**
  - **`0-ULP` exactness:** Required for dyadic subsample offsets, `CartesianSpace` power-of-two
    identities, integer shift-rounded supersampling, and intra-host scalar- vs. SIMD-lane parity
    (`eval_1` vs. `eval_4` / `eval_2` under matching FMA dispatch).
  - **`1–2 ULP` host-`libm` tolerances:** Reserved strictly for transcendental operations
    (`f64::exp` in exponential zoom, `ln`/`atan2`/`cos`/`sin` in smooth coloring, shading, and
    viewport rotation) whose rounding varies by 1 ULP across platform math libraries.

## 4. Three-Tier Verification Cadence & Static Isolation

1. **Tier 1 (`just fix` + `just check`, `< 2.0 s` per-test timeout):** Compiles the `project.toml` +
   `.github/ci.toml` Target-DAG in `tools/tasks/check/` (`--all`, `--explain`, `-j N`, automatically
   uncached under `CI=1`, storing content-addressed SHA-256 node stamps under `.cache/check/`
   alongside `.cache/{cspell,pytest,ruff,rumdl}`) to run only stale formatters, linters, parallel
   prebuilt `tarski check --domain=...` verifiers, check-first `cargo clippy --fix`, dual
   `cargo-deny`, contract freshness, pure-crate `wasm32-unknown-unknown` library checks (omitting
   `--all-targets` because test harnesses spawn OS threads), `check-tarski` clippy/rustdoc/nextest +
   `--doc` checks, parallel workspace unit + `--doc` tests, and production UI bundle and
   `check-embed` checks concurrently in topological order.
   - _Static environment isolation:_ `.cargo/config.toml` and `.config/nextest.toml` set static
     hermetic `[env]` (`GIT_CONFIG_GLOBAL = ""`, `GIT_CONFIG_NOSYSTEM = "1"`,
     `PROPTEST_DISABLE_FAILURE_PERSISTENCE = "1"`, `2 s` slow-timeout), and Python `conftest.py`
     strips `GIT_*` environment variables and uses `--no-gpg-sign` on temporary Git commits—never
     mutating global `USERPROFILE` or `LOCALAPPDATA`.
2. **Tier 2 (`just check-deep`):** Compiles the Tier-2 Target-DAG nodes (`check-miri`,
   `check-deep-native`, `check-deep-wasm`, and `check-deep-browser`, supporting `--all`,
   `--explain`, and `-j N` with content-addressed `.cache/check/` stamps) to run nightly
   `cargo miri test --lib` over atomic, `+avx2,+fma` SIMD, and `fractal_wasm`
   shared-memory/cooperative modules, `tarski check-symbols` across baseline non-FMA thin-LTO
   `[profile.release-symbols]` native host binaries (`fractal_explorer`, `bench_render`; PE
   `.idata`, ELF, Mach-O) and unstripped `wasm32-unknown-unknown` artifacts (`bench_render.wasm`,
   `libfractal_engine.rlib`, and parallel dual-target `wasm-threaded` / `wasm-single`
   `fractal_wasm.wasm`, audited on Ubuntu in CI) to prove `0` software `libm::fma`/`fmaf` linkage,
   `release-symbols --features deep-tests` numerical, metamorphic, stateful-trace, and
   parser-totality oracles, and the deterministic headless browser E2E smoke suite
   (`just check-deep-browser`, ordered after `check-deep-wasm` locally via generic `job_deps` to
   reuse `release-symbols` Wasm without races and running on an `ubuntu`-only `deep-browser` CI lane
   with cached pinned Playwright Chromium, `playwright-core` in root `devDependencies` only,
   `node --test`, isolated `target/e2e-web-dist`, compositor pixel oracles, and zero fixed-sleep
   calls). Run locally before committing changes to `crates/` or UI hosts.
3. **Tier 3 — Diff-Scoped Mutation Audits (`just check-mutants` / `just check-mutants-tarski`):**
   Runs `cargo mutants --in-diff` via `tools/tasks/mutants.py` over changed workspace Rust files
   against `origin/main` (enforcing `cargo-mutants` version parity with `.github/ci.toml` and
   auto-creating each workspace's configured `output` directory). Locally, `just check-mutants`
   discovers and audits both configured Rust workspaces (`Cargo.toml` and `tools/tarski/Cargo.toml`)
   and skips any workspace with an empty Rust diff, while `just check-mutants-tarski` scopes
   strictly to `tools/tarski/Cargo.toml` (`--manifest-path`, `cwd`-local `.cargo/mutants.toml`, and
   `git diff --relative=<workspace>`). On Linux PR CI (`pr_only = true`, `CARGO_MUTANTS_JOBS = "2"`,
   skipped on `workflow_dispatch`), `check-mutants` (`crates/**/*.rs`, `.cargo/mutants.toml`,
   `--manifest-path Cargo.toml`) and `check-mutants-tarski` (`tools/tarski/crates/**/*.rs`,
   `tools/tarski/.cargo/mutants.toml`, `--manifest-path tools/tarski/Cargo.toml`) run as isolated
   jobs so `S0` and `S1` mutation audits remain decoupled; both `.cargo/mutants.toml` configs keep
   `gitignore = true`, `test_tool = "nextest"`, `additional_cargo_args = ["--locked"]`, and strictly
   principled non-behavioral exclusions (`impl fmt::Display for `, plus `S1` cross-arch SIMD modules
   and proven equivalent/bootstrap guards). Run locally before Round-1 `review-loop` on branches
   modifying non-trivial numerical, concurrency, kernel, wire-validation, or verifier logic under
   `crates/` or `tools/tarski/crates/`.
