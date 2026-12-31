# Cross-platform binary-only task runner (`just >= 1.57.0`).
# Every recipe line invokes an unquoted binary with double-quoted glob/config arguments.

[windows]
set shell := ["cmd.exe", "/d", "/c"]

alias page := run-page-release
alias page-dev := run-page-dev
alias run := run-server-release
alias run-dev := run-server-dev

# List available recipes
default:
  just --list

# Install locked Node.js, Python, and Rust dependencies
install:
  npm ci
  uv sync --locked
  cargo-deny fetch db
  cargo fetch --locked
  cargo fetch --locked --manifest-path tools/tarski/Cargo.toml

# Remove Rust, UI, and TypeScript build artifacts (preserving tools/tarski/target/)
clean:
  cargo clean
  uv run --no-project --python 3.15 python -m tools.tasks.clean build

# Remove all build artifacts, caches, and local dependency directories
clean-all: clean
  uv run --no-project --python 3.15 python -m tools.tasks.clean all

# Launch embedded release server binary in browser
run-server-release *args: build-ui-server
  cargo run --locked --release -p fractal_server --features embed-assets -- {{args}}

# Launch debug Rust server alongside Vite HMR dev server
run-server-dev *args: build-server-dev
  uv run --locked python -m tools.launcher.dev {{args}}

# Launch built static WebAssembly page preview in browser
run-page-release *args: build-page-release
  uv run --locked python -m tools.launcher.page {{args}}

# Launch debug WebAssembly page alongside Vite HMR dev server
run-page-dev *args: build-page-dev
  uv run --locked python -m tools.launcher.page --dev {{args}}

# Build production UI bundle and embedded release server binary
build-server-release: build-ui-server
  cargo build --locked -p fractal_server --release --features embed-assets

# Build debug Rust server binary
build-server-dev:
  cargo build --locked -p fractal_server

# Build release WebAssembly binaries and production GitHub Pages bundle
[env("FRACTAL_REQUIRE_WASM", "1")]
build-page-release: check-types-ui
  uv run --locked python -m tools.tasks.build_wasm --profile release --stage-dir target/wasm-stage
  npx vite build --config fractal-explorer-ui/src/web/vite.config.ts

# Build debug WebAssembly binaries staged for Vite HMR page development
build-page-dev:
  uv run --locked python -m tools.tasks.build_wasm --profile dev --stage-dir target/wasm-stage

# Typecheck frontend TypeScript and build production desktop server UI bundle
build-ui-server: check-types-ui
  npx vite build --config fractal-explorer-ui/src/server/vite.config.ts

# Typecheck frontend TypeScript and build both production UI bundles
build-ui: build-ui-server
  npx vite build --config fractal-explorer-ui/src/web/vite.config.ts

# Compile VS Code extension and package zero-dependency .vsix archive
package-vsix:
  npx tsc -b tools/vscode-tarski/tsconfig.json
  uv run --locked python -m tools.tasks.package_vsix

# Compile, package, and install the zero-dependency VS Code .vsix extension locally
install-vsix *args:
  npx tsc -b tools/vscode-tarski/tsconfig.json
  uv run --locked python -m tools.tasks.package_vsix --install {{args}}

# Run incremental content-addressed Tier-1 static verification, tests, embed check, and audits
check *args:
  uv run --no-project --python 3.15 python -S -m tools.tasks.check check {{args}}

# Compile, lint, doc-check, and self-test the Stratum S0 verifier workspace
[env("CLIPPY_CONF_DIR", ".")]
check-tarski:
  cargo clippy --locked --manifest-path tools/tarski/Cargo.toml --workspace --all-targets -- -D warnings
  cargo doc --locked --manifest-path tools/tarski/Cargo.toml --workspace --no-deps --config "build.rustdocflags=['-D','warnings']"
  cargo nextest run --locked --config-file .config/nextest.toml --manifest-path tools/tarski/Cargo.toml --workspace
  cargo test --doc --locked --manifest-path tools/tarski/Cargo.toml --workspace
  cargo build --locked --manifest-path tools/tarski/Cargo.toml --bin tarski

# Verify repository topology, file budgets, config sorting, wire contracts, and proof-ref parity
check-architecture:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check --domain=topology,proofs

# Reject threshold or waiver relaxations on changes touching Stratum S1
check-thresholds:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check-thresholds

# Report non-blocking Git co-change, stem-count, surface-ratio, waiver, and UI bundle telemetry
metrics:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- metrics

# Verify generated GitHub Actions workflows match .github/ci.toml
check-ci:
  uv run --locked python -m tools.ci.generator --check

# Run incremental Tier-2 Miri checks, release numerical oracles, FMA audits, and browser E2E tests
check-deep *args:
  uv run --no-project --python 3.15 python -S -m tools.tasks.check deep {{args}}

# Run nightly Miri atomic, SIMD, and Wasm shared-memory verification
check-miri:
  cargo +nightly-2026-12-03 miri setup
  cargo +nightly-2026-12-03 miri test --locked --lib --config "target.'cfg(all())'.rustflags=['-D','warnings']" -p fractal_core -- safe_image:: task_control::
  cargo +nightly-2026-12-03 miri test --locked --lib --config "target.'cfg(all())'.rustflags=['-D','warnings']" --config "target.x86_64-unknown-linux-gnu.rustflags=['-C','target-feature=+avx2,+fma']" --config "target.x86_64-pc-windows-msvc.rustflags=['-C','target-feature=+avx2,+fma']" --config "target.x86_64-apple-darwin.rustflags=['-C','target-feature=+avx2,+fma']" -p fractal_engine -- fractals::simd:: render::wake::
  cargo +nightly-2026-12-03 miri test --locked --lib --config "target.'cfg(all())'.rustflags=['-D','warnings']" -p fractal_wasm

# Run release numerical deep oracles and native non-FMA symbol audits
check-deep-native:
  cargo test --locked --profile release-symbols -p fractal_engine --test it --features deep-tests
  cargo build --locked --profile release-symbols --config "target.x86_64-unknown-linux-gnu.rustflags=['-C','target-feature=-fma']" --config "target.x86_64-pc-windows-msvc.rustflags=['-C','target-feature=-fma']" --config "target.x86_64-apple-darwin.rustflags=['-C','target-feature=-fma']" -p fractal_server --bin fractal_explorer -p fractal_state --example bench_render
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check-symbols target/release-symbols/fractal_explorer target/release-symbols/examples/bench_render

# Run WebAssembly release-symbols software-FMA symbol audits
check-deep-wasm:
  cargo build --locked --profile release-symbols --target wasm32-unknown-unknown --target-dir target/wasm-audit -p fractal_engine --lib -p fractal_state --example bench_render
  uv run --locked python -m tools.tasks.build_wasm --profile release-symbols
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check-symbols target/wasm-audit/wasm32-unknown-unknown/release-symbols/examples/bench_render.wasm target/wasm-audit/wasm32-unknown-unknown/release-symbols/libfractal_engine.rlib .cache/wasm-threaded/wasm32-unknown-unknown/release-symbols/fractal_wasm.wasm .cache/wasm-single/wasm32-unknown-unknown/release-symbols/fractal_wasm.wasm

# Build embedded server, Wasm web bundle, and run headless browser E2E smoke suite
[env("FRACTAL_REQUIRE_WASM", "1")]
check-deep-browser:
  npx vite build --config fractal-explorer-ui/src/server/vite.config.ts
  cargo build --locked -p fractal_server --release --features embed-assets
  uv run --locked python -m tools.tasks.build_wasm --profile release-symbols --stage-dir target/wasm-stage
  npx vite build --config fractal-explorer-ui/src/web/vite.config.ts --outDir ../target/e2e-web-dist
  node --test "fractal-explorer-ui/tests/e2e_browser/**/*_test.ts"

# Run local Tier-3 diff-scoped Rust mutation audit across all workspaces against origin/main
check-mutants:
  uv run --locked python -m tools.tasks.mutants

# Run local Tier-3 diff-scoped Rust mutation audit for tools/tarski against origin/main
check-mutants-tarski:
  uv run --locked python -m tools.tasks.mutants --manifest-path tools/tarski/Cargo.toml

# Audit S1 and S0 Rust dependency graphs and advisories offline
check-deny:
  cargo-deny --locked --offline check
  cargo-deny --manifest-path tools/tarski/Cargo.toml --locked --offline check

# Build production UI, run bundle smoke test, and verify Rust embed-assets
check-embed: build-ui
  node --test "fractal-explorer-ui/tests/bundle_smoke/**/*_test.ts"
  cargo clippy --locked -p fractal_server --all-targets --features embed-assets -- -D warnings
  cargo test --locked -p fractal_server --features embed-assets

# Check code formatting across all languages
check-format: check-format-oxfmt check-format-python check-format-rust check-format-toml

# Check static types across Python and TypeScript
check-types: check-types-python check-types-ts

# Run all linters across CSS, HTML, TypeScript, Markdown, Python, Rust, Wasm, docs, TOML, and workflows
check-lint: check-lint-css check-lint-html check-lint-ts check-lint-ts-ast check-lint-markdown check-lint-python check-lint-python-ast check-lint-rust check-lint-wasm check-doc-rust check-lint-rust-ast check-lint-toml check-lint-workflows

# Run all unit and doc test suites
check-tests: check-tests-python check-tests-rust check-tests-ui check-tests-vsix

# Regenerate contracts, ci.yaml, and auto-fix lint and formatting issues incrementally
fix *args:
  uv run --no-project --python 3.15 python -S -m tools.tasks.check fix {{args}}

# Regenerate TypeScript *_api.ts contracts from Rust DTOs and constants
fix-contracts:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- emit-contracts

# Regenerate GitHub Actions workflows from .github/ci.toml
fix-ci:
  uv run --locked python -m tools.ci.generator

# Auto-format all languages
fix-format: fix-format-oxfmt fix-format-python fix-format-rust fix-format-toml

# Apply automatic lint fixes across Stratum S0 rules, TypeScript, Markdown, Python, and Rust
fix-lint: fix-lint-tarski fix-lint-ts fix-lint-markdown fix-lint-python fix-lint-rust

# Auto-fix mechanical Stratum S0 ordering and spacing rules
fix-lint-tarski:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- fix

# Check repository spelling
check-spelling:
  npx cspell "**" --no-progress --show-suggestions --cache --cache-location .cache/cspell

# Check oxfmt formatting
check-format-oxfmt:
  npx oxfmt . --check

# Format files with oxfmt
fix-format-oxfmt:
  npx oxfmt . --write

# Check Python formatting with ruff
check-format-python:
  uv run --locked ruff format . --check

# Format Python files with ruff
fix-format-python:
  uv run --locked ruff format .

# Check Rust formatting across S1 workspace and S0 tarski with nightly rustfmt
check-format-rust:
  cargo +nightly-2026-12-03 fmt -- --check
  cargo +nightly-2026-12-03 fmt --manifest-path tools/tarski/Cargo.toml -- --check

# Format Rust files across S1 workspace and S0 tarski with nightly rustfmt
fix-format-rust:
  cargo +nightly-2026-12-03 fmt
  cargo +nightly-2026-12-03 fmt --manifest-path tools/tarski/Cargo.toml

# Check TOML formatting with tombi
check-format-toml:
  uv run --locked tombi format --check

# Format TOML files with tombi
fix-format-toml:
  uv run --locked tombi format

# Typecheck Python tooling and agent scripts
check-types-python:
  uv run --locked basedpyright

# Typecheck frontend TypeScript project without compiling the VS Code extension
[private]
check-types-ui:
  npx tsc -b fractal-explorer-ui/tsconfig.json

# Typecheck TypeScript composite projects
check-types-ts:
  npx tsc -b fractal-explorer-ui/tsconfig.json tools/vscode-tarski/tsconfig.json

# Lint CSS stylesheets with S0 native CSS analyzer
check-lint-css:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check --domain=css

# Lint HTML documents with S0 strict-HTML analyzer
check-lint-html:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check --domain=html

# Lint TypeScript with oxlint and knip
check-lint-ts:
  npx oxlint .
  npx knip
  npx knip --production

# Lint TypeScript source files with S0 TypeScript AST rules
check-lint-ts-ast:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check --domain=ts

# Auto-fix TypeScript lint issues
fix-lint-ts:
  npx oxlint . --fix

# Lint Markdown documents with rumdl
check-lint-markdown:
  uv run --locked rumdl check . --deny-config-warnings

# Auto-fix Markdown lint issues
fix-lint-markdown:
  uv run --locked rumdl check . --fix --deny-config-warnings

# Lint Python files with ruff
check-lint-python:
  uv run --locked ruff check .

# Lint Python source files with S0 Python AST analyzer
check-lint-python-ast:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check --domain=python

# Auto-fix Python lint issues
fix-lint-python:
  uv run --locked ruff check . --fix

# Lint native Stratum S1 workspace crates with clippy
[env("CLIPPY_CONF_DIR", ".")]
check-lint-rust:
  cargo clippy --locked --workspace --all-targets --features fractal_engine/deep-tests -- -D warnings

# Lint WebAssembly Stratum S1 crates with clippy (baseline and simd128)
[env("CLIPPY_CONF_DIR", ".")]
check-lint-wasm:
  cargo clippy --locked --target wasm32-unknown-unknown -p fractal_core -p fractal_engine -p fractal_state -p fractal_wasm --lib --examples -- -D warnings
  cargo clippy --locked --target wasm32-unknown-unknown --config "target.wasm32-unknown-unknown.rustflags=['-C','target-feature=+simd128']" -p fractal_engine -p fractal_wasm --lib -- -D warnings

# Verify Stratum S1 workspace rustdoc links and warnings
check-doc-rust:
  cargo doc --locked --workspace --no-deps --config "build.rustdocflags=['-D','warnings']"

# Lint Rust source files with S0 Rust outline and hygiene rules
check-lint-rust-ast:
  cargo run --locked --manifest-path tools/tarski/Cargo.toml -- check --domain=rust

# Auto-fix Rust clippy lints across S1 workspace and S0 tarski (check-first)
[env("CLIPPY_CONF_DIR", ".")]
fix-lint-rust *args:
  uv run --no-project --python 3.15 python -S -m tools.tasks.check fix-lint-rust {{args}}

# Lint TOML files with tombi
check-lint-toml:
  uv run --locked tombi lint --error-on-warnings

# Audit GitHub Actions workflows offline with zizmor
check-lint-workflows:
  uv run --locked zizmor --offline .github

# Run Python unit tests with pytest
check-tests-python:
  uv run --locked pytest -n auto --maxprocesses=8 --dist worksteal

# Run Rust unit and doc tests
check-tests-rust:
  cargo nextest run --locked --workspace
  cargo test --doc --locked --workspace

# Run frontend UI unit tests
check-tests-ui:
  node --test "fractal-explorer-ui/src/**/*_test.ts" "fractal-explorer-ui/vite_config_test.ts"

# Compile VS Code extension, run unit tests, and verify .vsix package integrity
check-tests-vsix:
  npx tsc -b tools/vscode-tarski/tsconfig.json
  node --test "tools/vscode-tarski/src/**/*_test.ts"
  uv run --locked python -m tools.tasks.package_vsix --verify
