---
name: ci-and-build-tooling
description: >-
  Use when modifying .github/ci.toml, GitHub Actions workflows/composite actions, tools/ci/, tools/launcher/, Makefile, or root
  Python/build/lint tool configurations.
---

# Declarative CI, `Makefile`, & Python Tooling

Follow these invariants whenever editing GitHub Actions workflows, declarative CI scripts, `Makefile` targets, or Python
tooling so local checks and cross-OS CI stay strictly synchronized.

## Declarative CI Architecture (`.github/ci.toml` -> `ci.yaml`)

- **Single source of truth:** Edit `.github/ci.toml` and `tools/ci/template.yaml`—never hand-edit `.github/workflows/ci.yaml`.
  Run `make fix` (`make fix-ci` + `oxfmt`) to regenerate `ci.yaml`; `make check-ci` and CI fail immediately on drift.
- **Dynamic runtime `paths`:** Job `paths` in `.github/ci.toml` are evaluated at CI runtime by `tools/ci/detect.py`
  (`determine-which-jobs`), **not** compiled into `ci.yaml`. Editing only `paths` in `ci.toml` legitimately produces zero diff
  in `ci.yaml` while still being validated by `tools/ci/config.py` and `tools/ci/test_ci.py`.
- **Single required branch-protection gate:** `tools/ci/gate.py` (`ci-gate`) aggregates all matrix and path-filtered jobs into
  one required status check and renders the `$GITHUB_STEP_SUMMARY` Markdown table.

## GitHub Actions Expression & YAML Hazards

- **Falsy `0` in `&&`/`||` ternaries:** GitHub Actions treats `0` as falsy, so `cond && 0 || 1` always evaluates to `1`. Put
  the non-zero truthy value first (e.g., `github.event_name != 'pull_request' && 1 || 0` for `fetch-depth`).
- **Cancelled gate runs:** Terminal gate jobs must use `if: always()`—never `if: always() && !cancelled()`, which lets
  cancelled PR runs conclude as `skipped` and pass branch protection.
- **Conditional action inputs:** When disabling `actions/setup-python` `cache` via `''`, also conditionally clear
  `cache-dependency-path` to `''` so the action does not emit cache warnings or fail on unused paths.
- **Rename-safe path detection:** Keep `--no-renames` on `git diff --name-only` in `tools/ci/detect.py` so moving a file across
  path boundaries triggers both source and destination jobs.
- **YAML plain-scalar quoting:** Ensure `tools/ci/generator.py` quotes plain-scalar hazards (`true`/`false`/`null`, numeric
  literals, colons, leading special characters) in both block values and flow mappings.

## `Makefile` & CI Parity

- **Exact naming & flag parity:** Keep `Makefile` target names, CLI flags, and `make help` descriptions aligned with
  `.github/ci.toml` (`check-format-*`, `check-lint-*` including `cargo doc --no-deps` under `-D warnings`, `check-types-*`,
  `check-tests-{linters,python,rust,ui}`, `check-deep`, `check-embed` / `build-release` scoped to `-p fractal_server`).
  `tools/ci/test_ci.py` enforces exact CLI command/flag alignment plus exhaustive workspace-crate (`crates/*`) and `tsconfig`
  path coverage.
- **Nightly Miri + stable toolchain ordering:** In `.github/ci.toml`, jobs combining Miri and stable Cargo commands
  (`check-deep`) must declare `toolchains = ["rust-miri", "rust"]` (nightly first, stable second) so `stable` remains the
  default toolchain for release oracle builds, and pass triple-scoped x86_64 target-feature flags so Apple Silicon / `aarch64`
  hosts stay unaffected.
- **Cross-platform commands & Windows live-IDE locks:** Use the `Makefile` Python helpers (`$(RM)`, `$(TOUCH)`) rather than
  POSIX-only `rm -rf` or `touch`, and keep `NPM_INSTALL := npm install --package-lock=false` on `Windows_NT` so local runs
  never hit `npm ci` file-lock permission crashes when VS Code (`oxc-vscode`) holds memory-mapped `.node` addons open (never
  silently retry past host/IDE lock or rebase errors—surface them immediately). When chaining commands in Windows PowerShell,
  use `; if ($LastExitCode -eq 0) { ... }`, never `&&`.

## Cross-OS Python 3.15+ Tooling & Test Hygiene

- **Strict standard-library Python:** Target Python 3.15+ standard library only (`ruff` per `.ruff.toml`, `basedpyright`
  `strict` for both root `pyrightconfig.json` and `.agents/pyrightconfig.json`). Use `pathlib.Path` over `os.path`,
  `logging`/`sys.stdout.write` over `print()`, and `sys.exit(...)` in CLI entrypoints.
- **Host-isolated Git subprocess tests:** Temporary Git repository tests (e.g., `.agents/skills/review-loop/scripts/tests/`)
  must pass `--no-gpg-sign` on commits and strip inherited `GIT_*` environment variables so developer host signing/config
  settings never break tests.
- **Win32 launcher (`tools/launcher/`):** Declare explicit `ctypes` argument and return type signatures for Win32 handles and
  close/flush subprocess streams deterministically.

## Clean-Checkout & Windows Build Gotchas

- **`RustEmbed` clean-checkout prerequisite (`target/ui-dist`):** Running raw `cargo clippy --all-features` or
  `--features embed-assets` on a fresh or `clean` tree before Vite builds the frontend fails because `RustEmbed` requires
  `target/ui-dist` at compile time. Run `make build-ui` (or `make check-embed` / `make check`) so `target/ui-dist` exists
  first.
- **Locked `fractal_explorer.exe` on Windows (`LNK1104` / `os error 5`):** A running `fractal_explorer` server holds an OS file
  lock on `target/{debug,release}/fractal_explorer.exe` on Windows, blocking `cargo test --workspace` or binary rebuilds. Stop
  the background server process first, or run `make check-embed` / crate-scoped checks while diagnosing.

## Verification

1. Fast iteration: `make check-ci`, `make check-lint-toml`, `make check-lint-python`, `make check-types-python`, and
   `make check-tests-python`.
2. Final gate: `make fix` followed by `make check` (plus `make check-deep` when modifying Miri or release-oracle CI commands).
