---
name: ci-and-build-tooling
description: >-
  Use when modifying project.toml, tarski.toml, .github/ci.toml, GitHub Actions
  workflows/composite actions, tools/ci/, tools/tasks/, tools/tarski/, tools/vscode-tarski/,
  tools/launcher/, justfile, mise.toml, rust-toolchain.toml, pyproject.toml, or root build/lint
  tool configurations.
---

# Declarative Target-DAG CI, `justfile`, Toolchains, & Python Tooling

Follow these invariants whenever editing root `.toml` manifests, GitHub Actions workflows,
declarative CI scripts, `justfile` recipes, toolchain pins, or Python tooling so local checks and
cross-OS CI stay strictly synchronized and drop-in portable.

## Declarative Target-DAG & Per-OS CI Architecture (`project.toml` + `.github/ci.toml` -> `ci.yaml`)

- **Manifest split (`project.toml` vs. `tarski.toml` vs. `.github/ci.toml`):**
  - `project.toml` owns project-specific layout, `[topology]` (with external-only
    `[topology.s1_crate_allowed_deps]`), the single-authority `[[targets]]` Target-DAG (`id`,
    `stratum`, `paths`, optional `exclude_paths`, `deps`, `artifact_deps`, `cargo_manifest`,
    `cargo_package`, enforcing `100%` tracked-file ownership, stratum classification, and
    Cargo/Python dependency sync), `[[contracts]]`, `[launcher]`, `[release]` (primary
    `trigger_targets`/`trigger_paths` gating binary releases plus `[[release.subprojects]]`
    `PATCH == 0` tag-only CI counters), `[review]`, and `[project].banned_project_identifiers`.
  - `tarski.toml` owns `100%`-portable framework lint policy (`[general]` including `<= 800`-line /
    `<= 46,080`-byte `file-budget`, `binary_asset_extensions` exempting static raster/font binaries
    from `file-budget` and `dir-stems`, `[framework_topology]`, alphabetically sorted
    `[[thresholds]]` via `config-sorted`) with zero project-specific identifiers (`tarski` enforces
    `project-portability` across `tools/**`, `tarski.toml`, and portable `.agents/skills/*`, plus
    `stale-manifest-path`, `stale-shell-entrypoint`, `stale-s1-allowed-dep`,
    `stale-suppression-exemption`, and `stale-portable-exemption` across `project.toml` and
    `tarski.toml`).
  - Edit `.github/ci.toml` (plus included `.github/ci-workflows.toml` for `[[lanes]]` and
    `[cache_warm]`) and `tools/ci/template.yaml`—never hand-edit `.github/workflows/ci.yaml` or
    `.github/workflows/cache-warm.yaml`. Run `just fix` (`just fix-ci` + `oxfmt`) to regenerate both
    workflows; `just check-ci` and CI fail immediately on drift.
- **Target-DAG change detection, lane-packed static per-OS unrolling, & exact-hash `tarski`
  caching:**
  - `tools/ci/targets.py` validates `project.toml` `[[targets]]`, `tools/ci/schema.py` owns the
    frozen schema dataclasses and static per-OS lane-leg IR (`expand_lane_legs`),
    `tools/ci/validate.py` enforces producer/consumer lane separation, `tool_deps` lane homogeneity,
    and `[cache_warm]` `hashFiles(...)` push-path parity, `tools/ci/permissions.py` audits
    least-privilege permissions across `.github/workflows/*.yaml`, `tools/ci/release/` owns release
    planning/packaging (`python -m tools.ci.release`), and `tools/ci/detect.py`
    (`determine-which-jobs`) evaluates changed PR files at runtime against `project.toml`
    `[[targets]]` (`deps` reverse-dependency propagation on target checks, `filter_globs` on
    syntax-only linters, and forward `job.tool_deps` propagation when `S0` verifiers change),
    emitting both fine-grained `<check_id>` and coarse `lane-<yaml_id>` boolean outputs.
  - `.github/ci.toml` separates fine-grained check definitions (`[[jobs]]`, consumed directly by
    local `just check` / `just check-deep` / `just fix`) from coarse homogeneous GitHub Actions
    runner lanes (`[[lanes]]`, declaring explicit `runners = [...]`, `checks = [...]`,
    `timeout_minutes`, `pr_only`, optional `shards` for horizontal `0/N..(N-1)/N` matrix sharding,
    and cross-lane `needs`; disjoint-runner `[[lanes]]` blocks may share `id` with a consistent
    `emoji` so OS-specific check subsets render under one logical lane name like `rust`) and
    optional `[cache_warm]` main-branch cache warmers. `tools/ci/generator.py` unrolls each lane
    statically per OS (`<lane_id>` on primary Ubuntu, `<lane_id>-<runner_id>` on Windows/macOS—zero
    OS `strategy.matrix` blocks, emitting `strategy.matrix.shard` only on lanes declaring
    `shards > 1`), deduplicates and conditionally gates check toolchains per lane, runs independent
    checks to completion on warm multi-check VMs (with an `if: always()` per-check
    `$GITHUB_STEP_SUMMARY` table), derives same-OS producer soft-`needs` for `tool_deps` lanes, and
    compiles `.github/workflows/cache-warm.yaml` from `[cache_warm]`.
  - `check-tarski` (`produces_tool = "tarski"`) runs only when `tools/tarski/**`,
    `rust-toolchain.toml`, `.clippy.toml`, `.config/nextest.toml`, or CI infra changes (no forced
    producer closure on non-`tarski` PRs). `tools/ci/validate.py` forbids mixing a `produces_tool`
    producer with its `tool_deps` consumers in the same lane: `s0-tarski` is a symmetric 3-OS
    shallow-clone producer lane (`ubuntu`, `windows`, `macos`, running `check-tarski` +
    `mode: save`), while Ubuntu's 7 repo-wide `tarski` consumers run in a separate `tarski` lane
    (`fetch_depth = 0`) so non-`tarski` PRs launch all consumer lanes immediately in parallel and
    lint failures never poison downstream lanes. `$/.github/actions/setup-tarski` restores the
    exact-hash `tarski-bin-<os>-<arch>-<hash>` binary via pinned `actions/cache/restore` (zero
    prefix `restore-keys`, with a `--bin tarski` miss fallback) and saves inline via
    `actions/cache/save` before LIFO `Swatinem/rust-cache` cleanup runs. The compiled read-only
    `.github/workflows/cache-warm.yaml` seeds `refs/heads/main` caches (`tarski-bin` +
    `tarski-debug` across 3 OSes, plus Ubuntu `.cache/miri-sysroot` and nightly `-Z build-std` Wasm
    target dirs) only when those inputs change on `main`. Downstream consumers receive static
    `TARSKI_BIN` job `env:` wiring (`git_diff.py` fails fast when `TARSKI_BIN` is set and missing,
    reuses warm `tools/tarski/target/debug/` locally, and auto-builds once when unset and
    missing/stale).
- **Single required branch-protection gate:** `tools/ci/gate.py` (`ci-gate`) aggregates all unrolled
  per-OS lane legs into one required status check and renders the `$GITHUB_STEP_SUMMARY` scorecard
  with each lane's scheduled check list.

## 4-Way Exact Version Parity & Binary-Only `justfile`

- **Exact `X.Y.Z` 4-way toolchain parity:** Keep exact `X.Y.Z` versions synchronized across the four
  host-tool surfaces: (1) `mise.toml` + 4-OS `mise.lock` (`linux-arm64`, `linux-x64`, `macos-arm64`,
  `windows-x64`), (2) `rust-toolchain.toml` (`clippy` + `wasm32-unknown-unknown`, parsed via
  standard-library `tomllib` in `tools/ci/config.py` to project `RUST_STABLE_TOOLCHAIN`,
  `components`, and `targets` into generated `ci.yaml` and `cache-warm.yaml`;
  `.github/actions/setup-rust/action.yaml` requires an explicit `toolchain` input with zero Bash
  TOML parsing, and `.github/actions/setup-tarski/action.yaml` passes bare `toolchain` +
  `RUSTUP_TOOLCHAIN` so cache-miss fallback builds skip unnecessary `clippy`/`wasm32` downloads),
  (3) `.github/ci.toml` (compiling both `ci.yaml` and `cache-warm.yaml` on `just fix`), and (4)
  `.github/workflows/release.yaml` (carrying `RUST_STABLE_TOOLCHAIN` in `env:`, plus locked Python
  dev tools in `pyproject.toml` + `uv.lock`). `tarski` `toolchain-parity` enforces exact semver
  parity across `mise.toml`, `rust-toolchain.toml`, `.github/ci.toml`, and
  `.github/workflows/release.yaml` (including `rust-toolchain.toml` <-> `release.yaml`
  `RUST_STABLE_TOOLCHAIN` lockstep), while `tools/ci/config_test/parity_test.py` additionally
  enforces 4-OS `mise.lock`, installed tool pins, `PLAYWRIGHT_VERSION` lockfile parity,
  `actions/cache` SHA parity across `.github/actions/setup-tarski/action.yaml` and
  `.github/actions/setup-playwright/action.yaml`, and compiled `.github/workflows/cache-warm.yaml`
  parity.
- **Binary-only `justfile` & `just --dump` CI parity:** Keep
  `[windows] set shell := ["cmd.exe", "/d", "/c"]` (`just >= 1.57.0`) and restrict every recipe
  command line to an unquoted binary name with double-quoted glob/config arguments (zero shell
  operators or `python -c` one-liners). Keep `justfile` recipe names, `[env(...)]` attributes, and
  CLI flags aligned with `.github/ci.toml` (`alias run := run-server-release` and
  `alias run-dev := run-server-dev` forwarding `*args` including `--no-open` in
  `tools/launcher/dev.py` while keeping `check-*`/`fix-*` without aliases, incremental
  content-addressed `check *args` / `check-deep *args` / `fix *args` / `fix-lint-rust *args` via
  `tools/tasks/check/` with tool caches consolidated under `.cache/`, `check-tarski` running
  `tarski` clippy, rustdoc, nextest, `--doc` doctests, and `cargo build --bin tarski` under
  `CLIPPY_CONF_DIR="."`, `check-architecture` running `tarski check --domain=topology,proofs`,
  `check-thresholds` with `fetch_depth = 0`, `check-format-*`, `check-lint-*` (with
  `check-lint-{css,html,ts-ast,python-ast,rust-ast}` running `tarski check --domain=<domain>`,
  `check-lint-ts` running `oxlint` + `knip`, `check-lint-python` running `ruff check`,
  `check-lint-rust` running native `--workspace` Clippy, `check-lint-wasm` running `wasm32` +
  `+simd128` Clippy, and `check-doc-rust` verifying `cargo doc`), `check-types-*` (with
  `build-page-release` and `build-ui-server` typechecking only the frontend composite
  `tsconfig.json` via a private UI typecheck recipe while `check-types-ts` continues typechecking
  both frontend and `tools/vscode-tarski/tsconfig.json`), `check-tests-{python,rust,ui,vsix}`,
  `package-vsix` / `install-vsix` (assembling and locally installing deterministic `.vsix` archives
  via standard-library `tools/tasks/package_vsix.py`), parallel Tier-2 `check-miri` (Ubuntu
  `x86_64`-only in CI with cached `.cache/miri-sysroot`, leading `cargo +<nightly> miri setup` so
  cache misses self-heal cleanly, and `-D warnings` because `aarch64` NEON is compiled out under
  `cfg(miri)`—re-add `"macos"` to `miri.runners` if `aarch64`/macOS Miri-enabled `unsafe` code is
  later added) / `check-deep-native` / `check-deep-wasm` / `check-deep-browser` (ordered after
  `check-deep-wasm` in local `just check-deep` via same-tier declarative `job_deps`, reusing
  `release-symbols` Wasm and `cache-wasm-build-std`, building into isolated `target/e2e-web-dist`,
  and running on an `ubuntu`-only `deep-browser` CI lane via `.github/actions/setup-playwright` with
  `.cache/ms-playwright` pre-warmed in `cache-warm.yaml` and `PLAYWRIGHT_VERSION` lockfile parity)
  (`tier = "deep"` on `[[jobs]]` in `.github/ci.toml`, defaulting to `"check"`, and driven locally
  via incremental `just check-deep` or standalone `just check-deep-browser`), and `check-tests-vsix`
  (ordered after `check-types-ts` via `job_deps = ["check-types-ts"]`), isolated Tier-3 diff-scoped
  `check-mutants` (`crates/**/*.rs`, `--manifest-path Cargo.toml`, parallel `mutants` lane) and
  `check-mutants-tarski` (`tools/tarski/crates/**/*.rs`, `--manifest-path tools/tarski/Cargo.toml`,
  `s0-mutants` lane with `needs = ["s0-tarski"]`) (`tier = "mutants"`, `pr_only = true` on
  `[[lanes]]`, Linux-only PR CI lanes plus unified local `just check-mutants` and scoped
  `just check-mutants-tarski` invoking `tools/tasks/mutants.py`), `check-embed` scoped to the host
  server crate, dual-lockfile `check-deny`, and local telemetry `just metrics`), verified via
  `just --dump --dump-format json` in `tools/ci/generator_test/` and `tools/ci/detect_test/` plus
  `doc-command-parity` across `AGENTS.md`, `README.md`, `.agents/**`, `docs/proofs/**`, and
  `docs/style/**`.
- **Isolated Stratum `S0` `tools/tarski` & dual-lockfile `cargo-deny`:** Keep `tools/tarski` in root
  `Cargo.toml` `[workspace].exclude` with its own `Cargo.lock` and `tools/tarski/deny.toml`
  (`multiple-versions = "allow"`), cached in isolation via `Swatinem/rust-cache` `cache-workspaces`
  in `.github/actions/setup-rust/action.yaml` (defaulting to `. -> target` for `S1` jobs and
  `tools/tarski -> target` on `tarski` jobs) and registered in `.vscode/settings.json`
  `rust-analyzer.linkedProjects`. Keep root `deny.toml` (`S1`) at `multiple-versions = "deny"` with
  `[[bans.skip]]` synchronized 1:1 with `.clippy.toml` `allowed-duplicate-crates` (enforced by
  `tarski` and `.agents/skills/dependency-upkeep/SKILL.md`).
- **`.venv`-safe Windows cleanup & PowerShell chaining:** Route `clean` / `clean-all` through
  `uv run --no-project --python 3.15 python -m tools.tasks.clean ...` (which discovers workspace
  `node_modules` from root `package.json`, parks `.venv\Scripts\python.exe` on the same volume,
  sweeps exited stubs, and re-executes `sys._base_executable` if ever launched from inside `.venv`),
  and keep `just install` enforcing frozen lockfiles across all platforms (`npm ci`,
  `uv sync --locked`, `cargo-deny fetch db`, `cargo fetch --locked`, and
  `cargo fetch --locked --manifest-path tools/tarski/Cargo.toml`) with `just fix` ordering
  `fix-contracts -> fix-ci -> fix-lint -> fix-format`. When chaining commands in Windows PowerShell
  5.1, use `; if ($LastExitCode -eq 0) { ... }`, never `&&`.
- **Nightly Wasm + pinned Rust ordering & test isolation:** Jobs combining nightly Wasm and pinned
  Cargo commands (`check-deep-wasm`) must declare nightly before pinned stable
  (`toolchains = ["python", "rust-wasm", "cache-wasm-build-std", "rust-wasm-audit"]`, caching
  `-Z build-std` target dirs via `actions/cache` because `Swatinem/rust-cache` prunes non-workspace
  `std`/`core` crates), while `check-miri` and `check-deep-native` pass triple-scoped `x86_64`
  target-feature flags so `aarch64` hosts stay unaffected. Keep static hermetic test `[env]`
  (`GIT_CONFIG_GLOBAL = ""`, `GIT_CONFIG_NOSYSTEM = "1"`,
  `PROPTEST_DISABLE_FAILURE_PERSISTENCE = "1"`) in `.cargo/config.toml` and `[profile.default]`
  `slow-timeout = { period = "2s", terminate-after = 1 }` in `.config/nextest.toml`.

## GitHub Actions Expression, `zizmor`, & YAML Hazards

- **Falsy `0` in `&&`/`||` ternaries:** GitHub Actions treats `0` as falsy, so `cond && 0 || 1`
  always evaluates to `1`. Put the non-zero truthy value first (e.g.,
  `github.event_name != 'pull_request' && 1 || 0` for `fetch-depth`, or explicit integer
  `fetch_depth` on `JobSpec`).
- **Cancelled gate runs & zero `$GITHUB_ENV` writes:** Terminal gate jobs must use `if: always()`
  (never `if: always() && !cancelled()`), and composite actions under `.github/actions/` must pass
  inputs via `env:` variables without writing to `$GITHUB_ENV` or `$GITHUB_PATH` (`zizmor --offline`
  enforces both `template-injection` and `github-env`).
- **Rename-safe path detection & YAML plain-scalar quoting:** Keep `--no-renames` on
  `git diff --name-only` in `tools/ci/detect.py`, and ensure `tools/ci/generator.py` quotes
  plain-scalar hazards (`true`/`false`/`null`, numeric literals, colons, leading special characters)
  across block mappings and sequences.
- **SHA-pinned `taiki-e/install-action` on Windows runners:** Pin third-party Actions to full
  40-char commit SHAs with `comment = "vX.Y.Z"`, keeping `taiki-e/install-action` `>= v2.90.19` so
  Windows `.zip` tools (`just`, `cargo-deny`) fall back to `7z` on `windows-2025` images lacking
  `unzip.exe` on `PATH`.

## Cross-OS Python 3.15+ Tooling & `pytest` Hygiene

Follow [`docs/style/05_python_and_tooling.md`](../../../docs/style/05_python_and_tooling.md) for
Python 3.15+ rules: single-run `"All"` `basedpyright` (`reportAny = "error"`, `# pyright: ignore`
confined to the 4 boundary decoders), `CWD`-excluding `PATH` executable resolution (`0` production
`S607` ignores, `S603` confined to the 12 subprocess boundary modules with bounded timeouts and
`--end-of-options` on dynamic Git revisions, zero `# noqa` or structured-grammar regexes),
`tarski check --domain=python` AST Stepdown/suppression/topology checks (`tarski.toml` and
`project.toml`), `NO_COLOR`-aware `0`/`1`/`2` CLIs, and hermetic parallel `pytest-xdist`
(`-n auto --maxprocesses=8 --dist worksteal`) `*_test.py` siblings (`conftest.py` stripping `GIT_*`
env vars and isolating unmarked tests from live `REPO_ROOT`/`cwd` unless marked
`@pytest.mark.live_repo`).

## Clean-Checkout & Windows Build Gotchas

- **`RustEmbed` clean-checkout prerequisite (`[project].ui_bundle_dir`):** Running raw
  `cargo clippy --all-features` or `--features embed-assets` before Vite builds the frontend fails
  because `RustEmbed` requires `target/ui-dist` at compile time. Run `just build-ui` (or
  `just check-embed` / `just check`) first.
- **Locked backend `.exe` on Windows (`LNK1104` / `os error 5`):** A running local server binary
  locks `target/{debug,release}/<backend_bin>.exe` on Windows; stop it before running workspace
  binary rebuilds.

## Verification

1. Incremental iteration: `just fix` and `just check` (`--explain` to inspect cache triggers; or
   targeted leaf recipes `just check-ci`, `just check-tarski`, `just check-lint-toml`,
   `just check-lint-python`, `just check-lint-python-ast`, `just check-types-python`, and
   `just check-tests-python`).
2. Cold / full gate: `just fix --all` followed by `just check --all` (plus `just check-deep` or
   `just check-deep-browser` when modifying Miri, release-oracle, or E2E browser CI commands).
