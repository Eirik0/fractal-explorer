---
name: ci-and-build-tooling
description: >-
  Use when modifying .github/ci.toml, GitHub Actions workflows/composite actions, tools/ci/,
  tools/py_repo_lint/, tools/repo_lint/, tools/launcher/, justfile, mise.toml, rust-toolchain.toml,
  pyproject.toml, or root build/lint tool configurations.
---

# Declarative CI, `justfile`, Toolchains, & Python Tooling

Follow these invariants whenever editing GitHub Actions workflows, declarative CI scripts,
`justfile` recipes, toolchain pins, or Python tooling so local checks and cross-OS CI stay strictly
synchronized.

## Declarative CI Architecture (`.github/ci.toml` -> `ci.yaml`)

- **Single source of truth:** Edit `.github/ci.toml` and `tools/ci/template.yaml`—never hand-edit
  `.github/workflows/ci.yaml`. Run `just fix` (`just fix-ci` + `oxfmt`) to regenerate `ci.yaml`;
  `just check-ci` and CI fail immediately on drift.
- **Dynamic runtime `paths`:** Job `paths` in `.github/ci.toml` are evaluated at CI runtime by
  `tools/ci/detect.py` (`determine-which-jobs`), **not** compiled into `ci.yaml`. Editing only
  `paths` in `ci.toml` legitimately produces zero diff in `ci.yaml` while still being validated by
  `tools/ci/config.py` and `tools/ci/config_test.py`.
- **Single required branch-protection gate:** `tools/ci/gate.py` (`ci-gate`) aggregates all matrix
  and path-filtered jobs into one required status check and renders the `$GITHUB_STEP_SUMMARY`
  Markdown table.

## 4-Way Exact Version Parity & Binary-Only `justfile`

- **Exact `X.Y.Z` 4-way toolchain parity:** Keep exact `X.Y.Z` versions synchronized across the four
  host-tool surfaces: (1) `mise.toml` + 4-OS `mise.lock` (`linux-arm64`, `linux-x64`, `macos-arm64`,
  `windows-x64`), (2) `rust-toolchain.toml` (`clippy` + `wasm32-unknown-unknown`, with
  `.github/actions/setup-rust/action.yaml` defaulting `toolchain` to `""`), (3) `.github/ci.toml`,
  and (4) `.github/workflows/release.yaml` (plus locked Python dev tools in `pyproject.toml` +
  `uv.lock`). `tools/ci/config_test.py` and `repo_lint` `toolchain-parity` reject any drift.
- **Binary-only `justfile` & `just --dump` CI parity:** Keep
  `[windows] set shell := ["cmd.exe", "/d", "/c"]` (`just >= 1.57.0`) and restrict every recipe
  command line to an unquoted binary name with double-quoted glob/config arguments (zero shell
  operators or `python -c` one-liners). Keep `justfile` recipe names, `[env(...)]` attributes, and
  CLI flags aligned with `.github/ci.toml` (`check-s0` setting `CLIPPY_CONF_DIR="."`,
  `check-thresholds` with `fetch_depth = 0`, `check-format-*` formatting both root workspace and
  `tools/repo_lint/Cargo.toml`, `check-lint-*` including `npx knip`, `tools.py_repo_lint`, and
  `cargo doc --no-deps` under `-D warnings`, `check-types-*`, `check-tests-{linters,python,rust,ui}`
  via `cargo nextest run` + `cargo test --doc --locked`, `check-deep`, `check-embed` scoped to
  `-p fractal_server`, dual-lockfile `check-deny`, and local telemetry `just metrics`), verified
  structurally via `just --dump --dump-format json` in `tools/ci/generator_test.py` and
  `tools/ci/detect_test.py`.
- **Isolated Stratum `S0` `tools/repo_lint` & dual-lockfile `cargo-deny`:** Keep `tools/repo_lint`
  in root `Cargo.toml` `[workspace].exclude` with its own `Cargo.lock` and
  `tools/repo_lint/deny.toml` (`multiple-versions = "allow"`), cached separately via
  `Swatinem/rust-cache` `workspaces` in `.github/actions/setup-rust/action.yaml` (`. -> target` and
  `tools/repo_lint -> target`) and registered in `.vscode/settings.json`
  `rust-analyzer.linkedProjects`. Keep root `deny.toml` (`S1`) at `multiple-versions = "deny"` with
  `[[bans.skip]]` synchronized 1:1 with `.clippy.toml` `allowed-duplicate-crates` (enforced by
  `repo_lint` and `.agents/skills/dependency-upkeep/SKILL.md`).
- **`.venv`-safe Windows cleanup & PowerShell chaining:** Route `clean` / `clean-all` through
  `uv run --no-project --python 3.15 python -m tools.ci.clean ...` (which parks
  `.venv\Scripts\python.exe` on the same volume, sweeps exited stubs, and re-executes
  `sys._base_executable` if ever launched from inside `.venv`), and keep `just install` enforcing
  frozen lockfiles across all platforms (`npm ci`, `uv sync --locked`, `cargo-deny fetch db`,
  `cargo fetch --locked`, and `cargo fetch --locked --manifest-path tools/repo_lint/Cargo.toml`)
  with `just fix` ordering `fix-ci -> fix-lint -> fix-format`. When chaining commands in Windows
  PowerShell 5.1, use `; if ($LastExitCode -eq 0) { ... }`, never `&&`.
- **Nightly Miri + pinned Rust ordering & test isolation:** Jobs combining Miri and pinned Cargo
  commands (`check-deep`) must declare `toolchains = ["rust-miri", "rust"]` (nightly first,
  `rust-toolchain.toml` second) and pass triple-scoped `x86_64` target-feature flags so `aarch64`
  hosts stay unaffected. Keep static hermetic test `[env]` (`GIT_CONFIG_GLOBAL = ""`,
  `GIT_CONFIG_NOSYSTEM = "1"`, `PROPTEST_DISABLE_FAILURE_PERSISTENCE = "1"`) in `.cargo/config.toml`
  and `[profile.default]` `slow-timeout = { period = "2s", terminate-after = 1 }` in
  `.config/nextest.toml`.

## GitHub Actions Expression & YAML Hazards

- **Falsy `0` in `&&`/`||` ternaries:** GitHub Actions treats `0` as falsy, so `cond && 0 || 1`
  always evaluates to `1`. Put the non-zero truthy value first (e.g.,
  `github.event_name != 'pull_request' && 1 || 0` for `fetch-depth`, or explicit integer
  `fetch_depth` on `JobSpec`).
- **Cancelled gate runs:** Terminal gate jobs must use `if: always()`—never
  `if: always() && !cancelled()`, which lets cancelled PR runs conclude as `skipped` and pass branch
  protection.
- **Rename-safe path detection & YAML plain-scalar quoting:** Keep `--no-renames` on
  `git diff --name-only` in `tools/ci/detect.py`, and ensure `tools/ci/generator.py` quotes
  plain-scalar hazards (`true`/`false`/`null`, numeric literals, colons, leading special characters)
  in both block values and flow mappings.
- **SHA-pinned `taiki-e/install-action` on Windows runners:** Pin third-party Actions to full
  40-char commit SHAs with `comment = "vX.Y.Z"`, keeping `taiki-e/install-action` `>= v2.90.19` so
  Windows `.zip` tools (`just`, `cargo-deny`) fall back to `7z` on `windows-2025` images lacking
  `unzip.exe` on `PATH`.

## Cross-OS Python 3.15+ Tooling & `pytest` Hygiene

Follow [`docs/style/05_python_and_tooling.md`](../../../docs/style/05_python_and_tooling.md) for
Python 3.15+ rules: single-run `"All"` `basedpyright` (`reportAny = "error"`, `# pyright: ignore`
confined to the 4 boundary decoders), `CWD`-excluding `PATH` executable resolution (`0` production
`S607` ignores, `S603` confined to the 7 subprocess boundary modules, zero `# noqa` or regexes),
`python -m tools.py_repo_lint` AST Stepdown/suppression checks (sharing `repo_lint.toml` and
`repo_lint_baseline.json`), `NO_COLOR`-aware `0`/`1`/`2` CLIs, and hermetic `pytest` `*_test.py`
siblings (`conftest.py` stripping `GIT_*` env vars).

## Clean-Checkout & Windows Build Gotchas

- **`RustEmbed` clean-checkout prerequisite (`target/ui-dist`):** Running raw
  `cargo clippy --all-features` or `--features embed-assets` before Vite builds the frontend fails
  because `RustEmbed` requires `target/ui-dist` at compile time. Run `just build-ui` (or
  `just check-embed` / `just check`) first.
- **Locked `fractal_explorer.exe` on Windows (`LNK1104` / `os error 5`):** A running
  `fractal_explorer` server locks `target/{debug,release}/fractal_explorer.exe` on Windows; stop it
  before running workspace binary rebuilds.

## Verification

1. Fast iteration: `just check-fast` (or `just check-ci`, `just check-lint-toml`,
   `just check-lint-python`, `just check-types-python`, and `just check-tests-python`).
2. Final gate: `just fix` followed by `just check` (plus `just check-deep` when modifying Miri or
   release-oracle CI commands).
