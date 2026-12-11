# Cross-platform binary-only task runner (`just >= 1.57.0`).
# Every recipe line invokes an unquoted binary with double-quoted glob/config arguments.

[windows]
set shell := ["cmd.exe", "/d", "/c"]

# List available recipes
default:
  just --list

# Install locked Node.js, Python, and Rust dependencies
install:
  npm ci
  uv sync --locked
  cargo-deny fetch db
  cargo fetch --locked

# Remove Rust, UI, and TypeScript build artifacts (preserving tools/repo-lint/target/)
clean:
  cargo clean
  uv run --no-project --python 3.15 python -m tools.ci.clean build

# Remove all build artifacts, caches, and local dependency directories
clean-all: clean
  uv run --no-project --python 3.15 python -m tools.ci.clean all

# Launch embedded release server binary in browser
run-server-release: build-ui
  cargo run --locked --release -p fractal_server --features embed-assets

# Launch debug Rust server alongside Vite HMR dev server
run-server-dev: build-server-dev
  uv run --locked python -m tools.launcher.dev

# Build production UI bundle and embedded release server binary
build-server-release: build-ui
  cargo build --locked -p fractal_server --release --features embed-assets

# Build debug Rust server binary
build-server-dev:
  cargo build --locked -p fractal_server

# Typecheck TypeScript and build production UI bundle
build-ui: check-types-ts
  npx vite build fractal-explorer-ui

# Run fast inner-loop checks and unit tests (skipping rustdoc, Vite bundle, and embed-assets)
check-fast: check-ci check-format check-types check-tests-linters check-tests-python check-tests-rust-unit check-tests-ui

# Run full Tier-1 static verification, unit + doc tests, embedded UI check, and dependency audit
check: check-ci check-spelling check-format check-types check-lint check-tests check-embed check-deny

# Verify generated .github/workflows/ci.yaml matches .github/ci.toml
check-ci:
  uv run --locked python -m tools.ci.generator --check

# Run Tier-2 Miri atomic/SIMD checks and release numerical deep oracles
check-deep:
  cargo +nightly-2026-12-03 miri test --locked -p fractal_core -- safe_image:: task_control::
  cargo +nightly-2026-12-03 miri test --locked --config "target.x86_64-unknown-linux-gnu.rustflags=['-C','target-feature=+avx2,+fma']" --config "target.x86_64-pc-windows-msvc.rustflags=['-C','target-feature=+avx2,+fma']" --config "target.x86_64-apple-darwin.rustflags=['-C','target-feature=+avx2,+fma']" -p fractal_engine -- fractals::simd::
  cargo test --locked --release -p fractal_engine --test deep_oracles --features deep-tests

# Audit Rust dependency graph and advisories offline
check-deny:
  cargo-deny --locked --offline check

# Build production UI, run bundle smoke test, and verify Rust embed-assets
check-embed: build-ui
  node --test fractal-explorer-ui/bundle.smoke.test.ts
  cargo clippy --locked -p fractal_server --all-targets --features embed-assets -- -D warnings
  cargo test --locked -p fractal_server --features embed-assets

# Check code formatting across all languages
check-format: check-format-oxfmt check-format-python check-format-rust check-format-toml

# Check static types across Python and TypeScript
check-types: check-types-python check-types-ts

# Run all linters across CSS, HTML, TypeScript, Markdown, Python, Rust, TOML, and workflows
check-lint: check-lint-css check-lint-html check-lint-ts check-lint-markdown check-lint-python check-lint-rust check-lint-toml check-lint-workflows

# Run all unit and doc test suites
check-tests: check-tests-linters check-tests-python check-tests-rust check-tests-ui

# Regenerate ci.yaml and auto-fix lint and formatting issues
fix: fix-ci fix-lint fix-format

# Regenerate .github/workflows/ci.yaml from .github/ci.toml
fix-ci:
  uv run --locked python -m tools.ci.generator

# Auto-format all languages
fix-format: fix-format-oxfmt fix-format-python fix-format-rust fix-format-toml

# Apply automatic lint fixes across CSS, TypeScript, Markdown, Python, and Rust
fix-lint: fix-lint-css fix-lint-ts fix-lint-markdown fix-lint-python fix-lint-rust

# Check repository spelling
check-spelling:
  npx cspell "**" --no-progress

# Check oxfmt formatting
check-format-oxfmt:
  npx oxfmt . --check

# Format files with oxfmt after regenerating ci.yaml
fix-format-oxfmt: fix-ci
  npx oxfmt . --write

# Check Python formatting with ruff
check-format-python:
  uv run --locked ruff format . --check

# Format Python files with ruff
fix-format-python:
  uv run --locked ruff format .

# Check Rust formatting with nightly rustfmt
check-format-rust:
  cargo +nightly-2026-12-03 fmt -- --check

# Format Rust files with nightly rustfmt
fix-format-rust:
  cargo +nightly-2026-12-03 fmt

# Check TOML formatting with tombi
check-format-toml:
  uv run --locked tombi format --check

# Format TOML files with tombi
fix-format-toml:
  uv run --locked tombi format

# Typecheck Python tooling and agent scripts
check-types-python:
  uv run --locked basedpyright
  uv run --locked basedpyright -p .agents

# Typecheck TypeScript composite projects
check-types-ts:
  npx tsc -b fractal-explorer-ui/tsconfig.json fractal-explorer-ui/tsconfig.node.json tools/linters/tsconfig.json

# Lint CSS stylesheets with stylelint
check-lint-css:
  npx stylelint "**/*.css" --ignore-path .gitignore

# Auto-fix CSS lint issues
fix-lint-css:
  npx stylelint "**/*.css" --fix --ignore-path .gitignore

# Validate HTML templates
check-lint-html:
  npx html-validate . --max-warnings 0

# Lint TypeScript and check unused exports
check-lint-ts:
  npx oxlint .
  npx knip

# Auto-fix TypeScript lint issues
fix-lint-ts:
  npx oxlint . --fix

# Lint Markdown documents and verify AGENTS.md budget
check-lint-markdown:
  uv run --locked rumdl check . --deny-config-warnings
  uv run --locked python -m tools.ci.agents_md

# Auto-fix Markdown lint issues
fix-lint-markdown:
  uv run --locked rumdl check . --fix --deny-config-warnings

# Lint Python files with ruff
check-lint-python:
  uv run --locked ruff check .

# Auto-fix Python lint issues
fix-lint-python:
  uv run --locked ruff check . --fix

# Lint Rust workspace with clippy and verify rustdoc links
check-lint-rust:
  cargo clippy --locked --workspace --all-targets --features fractal_engine/deep-tests -- -D warnings
  cargo doc --locked --workspace --no-deps --config "build.rustdocflags=['-D','warnings']"

# Auto-fix Rust clippy lints
fix-lint-rust:
  cargo clippy --locked --fix --workspace --all-targets --features fractal_engine/deep-tests --allow-dirty --allow-staged

# Lint TOML files with tombi
check-lint-toml:
  uv run --locked tombi lint --error-on-warnings

# Audit GitHub Actions workflows offline with zizmor
check-lint-workflows:
  uv run --locked zizmor --offline .github

# Run custom linter unit tests
check-tests-linters:
  node --test "tools/linters/**/*.test.ts"

# Run Python unit tests with pytest
check-tests-python:
  uv run --locked pytest

# Run Rust unit tests via cargo-nextest (fast inner-loop helper)
[private]
check-tests-rust-unit:
  cargo nextest run --locked --workspace

# Run Rust unit and doc tests
check-tests-rust:
  cargo nextest run --locked --workspace
  cargo test --doc --locked

# Run frontend UI unit tests
check-tests-ui:
  node --test "fractal-explorer-ui/src/**/*.test.ts"
