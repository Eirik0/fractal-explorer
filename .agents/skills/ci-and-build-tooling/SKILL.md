---
name: ci-and-build-tooling
description: >-
  Use when modifying .github/ci.toml, GitHub Actions workflows/composite actions, tools/ci/,
  tools/launcher/, justfile, mise.toml, rust-toolchain.toml, pyproject.toml, or root build/lint
  tool configurations.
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

- **Exact `X.Y.Z` 4-way toolchain parity:** Keep exact `X.Y.Z` versions synchronized across
  `mise.toml` + 4-OS `mise.lock` (`linux-arm64`, `linux-x64`, `macos-arm64`, `windows-x64`),
  `rust-toolchain.toml` (`1.100.1` + `wasm32-unknown-unknown`, with
  `.github/actions/setup-rust/action.yaml` defaulting `toolchain` to `""`), `.github/ci.toml` /
  `.github/workflows/release.yaml`, and `pyproject.toml` + `uv.lock` (`astral-sh/setup-uv` +
  `uv sync --locked`). `tools/ci/config_test.py` enforces exact `X.Y.Z` alignment across all four
  surfaces.
- **Binary-only `justfile` & `just --dump` CI parity:** Keep
  `[windows] set shell := ["cmd.exe", "/d", "/c"]` (`just >= 1.57.0`) and restrict every recipe
  command line to an unquoted binary name with double-quoted glob/config arguments (zero shell
  operators or `python -c` one-liners). Keep `justfile` recipe names and CLI flags aligned with
  `.github/ci.toml` (`check-format-*`, `check-lint-*` including `npx knip` and `cargo doc --no-deps`
  under `-D warnings`, `check-types-*`, `check-tests-{linters,python,rust,ui}` via
  `cargo nextest run` + `cargo test --doc --locked`, `check-deep`, and `check-embed` scoped to
  `-p fractal_server`), verified structurally via `just --dump --dump-format json` in
  `tools/ci/config_test.py`.
- **`.venv`-safe Windows cleanup & PowerShell chaining:** Route `clean` / `clean-all` through
  `uv run --no-project --python 3.15 python -m tools.ci.clean ...` (which parks
  `.venv\Scripts\python.exe` on the same volume, sweeps exited stubs, and re-executes
  `sys._base_executable` if ever launched from inside `.venv`), and keep `just install` enforcing
  frozen lockfiles across all platforms (`npm ci`, `uv sync --locked`, `cargo-deny fetch db`,
  `cargo fetch --locked`) with `just fix` ordering `fix-ci -> fix-lint -> fix-format`. When chaining
  commands in Windows PowerShell 5.1, use `; if ($LastExitCode -eq 0) { ... }`, never `&&`.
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

- **Single-run `"All"` `basedpyright` (`reportAny = "error"`), Imperative-Shell `S603`/`S607`
  quarantine, & zero `# noqa`:** Configure `ruff` in `.ruff.toml` (ignoring `D100..D107` globally,
  keeping `S607` globally active across production code via `CWD`-excluding `PATH` executable
  resolution, scoping `S603` `per-file-ignores` strictly to the 7 Imperative-Shell subprocess
  boundary modules, and allowing `PLR2004`/`S101`/`S603`/`S607` on `*_test.py` / `*test_support.py`
  and `PLR2004`/`S101` on `conftest.py`, with zero inline `# noqa` comments) and run a single root
  `uv run --locked basedpyright` (`pythonPlatform = "All"`, `strict`, `reportAny = "error"`).
  Confine `# pyright: ignore[reportAny]` strictly to the 4 declarative JSON/TOML boundary decoders
  (`tools/ci/decoders.py`, `review_loop/decoders.py`, `git_guard.py`, `ask_guard.py`).
- **Win32 `ctypes` `Protocol`s, `NO_COLOR`, & `0`/`1`/`2` exit codes:** Type Win32 console FFI via
  `typing.Protocol` callables (zero `ctypes.POINTER`), honor `NO_COLOR` and `isatty()`, use
  `pathlib.Path` over `os.path` and `logging`/`sys.stdout.write` over `print()`, and return `0`
  (ok), `1` (check/runtime failure), or `2` (CLI usage error).
- **Co-located `pytest`/`Hypothesis` `*_test.py` suites:** Co-locate per-module `<stem>_test.py`
  siblings under `pyproject.toml` (`--import-mode=importlib`, `0`-byte `tools/__init__.py`, root
  `conftest.py` stripping `GIT_*` env vars, and `--no-gpg-sign` on temporary Git commits; avoid
  function-scoped fixtures like `tmp_path` inside `@given` property tests).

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
