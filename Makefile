# --- Configuration for make ---

# Suppress predefined rules
MAKEFLAGS += --no-builtin-rules
# Clear suffixes
.SUFFIXES:

# --- Files and Directories ---

## General

UI_ROOT_DIR := fractal-explorer-ui
LINTERS_ROOT_DIR := tools/linters

## node.js - npm

NODE_MODULES_DIR := node_modules
NODE_MANIFEST_FILES := \
	.npmrc \
	$(UI_ROOT_DIR)/package.json \
	package-lock.json \
	package.json \

UI_TSCONFIG_FILE := $(UI_ROOT_DIR)/tsconfig.json
UI_NODE_TSCONFIG_FILE := $(UI_ROOT_DIR)/tsconfig.node.json
LINTERS_TSCONFIG_FILE := $(LINTERS_ROOT_DIR)/tsconfig.json
ALL_TSCONFIG_FILES := $(UI_TSCONFIG_FILE) $(UI_NODE_TSCONFIG_FILE) $(LINTERS_TSCONFIG_FILE)

NODE_DEPENDENCIES_SENTINEL := $(NODE_MODULES_DIR)/.make.dependencies-installed

## python - venv

VENV_DIR := .venv

SYSTEM_PYTHON := python3
VENV_BIN_DIR := $(VENV_DIR)/bin
EXE_EXT :=
ifeq ($(OS),Windows_NT)
	SYSTEM_PYTHON := python
	VENV_BIN_DIR := $(VENV_DIR)/Scripts
	EXE_EXT := .exe
endif

VENV_PYTHON := $(VENV_BIN_DIR)/python$(EXE_EXT)
VENV_PIP := $(VENV_BIN_DIR)/pip$(EXE_EXT)

VENV_REQUIREMENTS_DEV_FILE := requirements-dev.txt

VENV_PIP_SENTINEL := $(VENV_DIR)/.make.pip-updated
VENV_REQUIREMENTS_SENTINEL := $(VENV_DIR)/.make.requirements-dev-installed

# --- Commands and Flags ---

## General

RM := $(SYSTEM_PYTHON) -c "import pathlib, shutil, sys; \
	[shutil.rmtree(p, True) if pathlib.Path(p).is_dir() else pathlib.Path(p).unlink(True) for p in sys.argv[1:]]"
TOUCH := $(SYSTEM_PYTHON) -c "import pathlib, sys; \
	[(pathlib.Path(p).parent.mkdir(parents=True, exist_ok=True), pathlib.Path(p).touch()) for p in sys.argv[1:]]"

## Node.js - npm

NPM_INSTALL := npm ci
ifeq ($(OS),Windows_NT)
	NPM_INSTALL := npm install --package-lock=false
endif
NODE := node
NPX := npx
TSC := $(NPX) tsc
VITE := $(NPX) vite

## Rust

CARGO := cargo
CARGO_BUILD := $(CARGO) build --locked
CARGO_DOC := $(CARGO) doc --locked
CARGO_TEST := $(CARGO) test --locked
CARGO_TOOLS_DIR := .cargo-tools
CARGO_DENY_VERSION := 0.22.2
CARGO_DENY := $(CARGO_TOOLS_DIR)/bin/cargo-deny$(EXE_EXT)
CARGO_DENY_SENTINEL := $(CARGO_TOOLS_DIR)/.make.cargo-deny-$(CARGO_DENY_VERSION)-installed
RUST_NIGHTLY_TOOLCHAIN := nightly-2026-12-03
CARGO_MIRI_TEST := $(CARGO) +$(RUST_NIGHTLY_TOOLCHAIN) miri test --locked
MIRI_X86_SIMD_CONFIG := \
	--config "target.x86_64-unknown-linux-gnu.rustflags=['-C','target-feature=+avx2,+fma']" \
	--config "target.x86_64-pc-windows-msvc.rustflags=['-C','target-feature=+avx2,+fma']" \
	--config "target.x86_64-apple-darwin.rustflags=['-C','target-feature=+avx2,+fma']"

## Linting and Formatting

CSPELL := $(NPX) cspell
HTML_VALIDATE := $(NPX) html-validate
KNIP := $(NPX) knip
OXFMT := $(NPX) oxfmt
OXLINT := $(NPX) oxlint
STYLELINT := $(NPX) stylelint
CLIPPY := $(CARGO) clippy --locked
RUST_FORMAT := $(CARGO) +$(RUST_NIGHTLY_TOOLCHAIN) fmt
BASEDPYRIGHT := $(VENV_BIN_DIR)/basedpyright$(EXE_EXT)
RUFF := $(VENV_BIN_DIR)/ruff$(EXE_EXT)
RUFF_FORMAT := $(RUFF) format
RUFF_CHECK := $(RUFF) check
RUMDL := $(VENV_BIN_DIR)/rumdl$(EXE_EXT)
RUMDL_CHECK := $(RUMDL) check
TOMBI := $(VENV_BIN_DIR)/tombi$(EXE_EXT)
TOMBI_FORMAT := $(TOMBI) format
TOMBI_LINT := $(TOMBI) lint
ZIZMOR := $(VENV_BIN_DIR)/zizmor$(EXE_EXT)

CARGO_DENY_FLAGS := --locked --offline
ifeq ($(CI),true)
	CARGO_DENY_FLAGS := --locked
endif

VERBOSE_MODE :=
ifeq ($(VERBOSE),1)
	VERBOSE_MODE := 1
endif
ifeq ($(CI),true)
	VERBOSE_MODE := 1
endif

CSPELL_OUTPUT_FLAG := --no-progress
VERBOSE_FLAG :=
STYLELINT_VERBOSE_FLAG :=
UNITTEST_VERBOSE_FLAG :=
ifeq ($(VERBOSE_MODE),1)
	CSPELL_OUTPUT_FLAG := --verbose
	VERBOSE_FLAG := --verbose
	STYLELINT_VERBOSE_FLAG := --formatter verbose
	UNITTEST_VERBOSE_FLAG := -v
endif

# --- Rules ---

## General

.DEFAULT_GOAL := help

.PHONY: \
	help \
	install \
	clean \
	clean-all \

help:
	@echo "Fractal Explorer Makefile"
	@echo "========================="
	@echo ""
	@echo "Environment:"
	@echo "  OS: $(OS)"
	@echo "  Shell: $(SHELL)"
	@echo ""
	@echo "General:"
	@echo "  install                - Install locked Node.js, Python, and Cargo dev tools"
	@echo "  clean                  - Remove Rust, UI, and TypeScript build artifacts"
	@echo "  clean-all              - Remove build artifacts and dependencies (node_modules, .venv, .cargo-tools)"
	@echo ""
	@echo "Server (Rust & UI):"
	@echo "  run-server-release     - Build embedded release binary and launch in browser"
	@echo "  run-server-dev         - Run debug server alongside Vite HMR dev server"
	@echo "  build-server-release   - Build production UI bundle and embedded release binary"
	@echo "  build-server-dev       - Build debug Rust server binary"
	@echo ""
	@echo "Checks & Linting:"
	@echo "  check                  - Run all checks (pass VERBOSE=1 for verbose output)"
	@echo "  check-deep             - Run Miri on atomic/SIMD modules and release numerical oracles"
	@echo "  check-embed            - Build production UI, run bundle smoke test, and verify Rust embed-assets"
	@echo "  fix                    - Regenerate ci.yaml and auto-fix formatting and linting issues"

install: $(NODE_DEPENDENCIES_SENTINEL) $(VENV_REQUIREMENTS_SENTINEL) $(CARGO_DENY_SENTINEL)

clean-all: clean
	$(RM) $(VENV_DIR)
	$(RM) $(NODE_MODULES_DIR)
	$(RM) $(UI_ROOT_DIR)/node_modules
	$(RM) $(CARGO_TOOLS_DIR)

clean:
	$(CARGO) clean
	$(RM) $(patsubst %.json,%.tsbuildinfo,$(ALL_TSCONFIG_FILES))

## Server & UI

.PHONY: \
	run-server-release \
	run-server-dev \
	build-server-release \
	build-server-dev \
	build-ui \

run-server-release: build-server-release
	target/release/fractal_explorer$(EXE_EXT)

run-server-dev: build-server-dev $(NODE_DEPENDENCIES_SENTINEL)
	$(SYSTEM_PYTHON) -m tools.launcher.dev

build-server-release: build-ui
	$(CARGO_BUILD) -p fractal_server --release --features embed-assets

build-server-dev:
	$(CARGO_BUILD) -p fractal_server

build-ui: check-types-ts
	$(VITE) build $(UI_ROOT_DIR)

## Development Dependencies

### Node modules

$(NODE_DEPENDENCIES_SENTINEL): $(NODE_MANIFEST_FILES)
	$(NPM_INSTALL)
	$(TOUCH) $(NODE_DEPENDENCIES_SENTINEL)

### Python venv

$(VENV_REQUIREMENTS_SENTINEL): $(VENV_PIP_SENTINEL) $(VENV_REQUIREMENTS_DEV_FILE)
	$(VENV_PIP) install -r $(VENV_REQUIREMENTS_DEV_FILE)
	$(TOUCH) $(VENV_REQUIREMENTS_SENTINEL)

$(VENV_PIP_SENTINEL): $(VENV_PYTHON)
	$(VENV_PYTHON) -m pip install --upgrade pip
	$(TOUCH) $(VENV_PIP_SENTINEL)

$(VENV_PYTHON):
	$(SYSTEM_PYTHON) -m venv $(VENV_DIR)

### Cargo tools

$(CARGO_DENY_SENTINEL):
	$(CARGO) install --locked --root $(CARGO_TOOLS_DIR) --version $(CARGO_DENY_VERSION) cargo-deny
	$(CARGO_DENY) fetch db
	$(CARGO) fetch --locked
	$(TOUCH) $(CARGO_DENY_SENTINEL)

## Checks and Fixes

.PHONY: \
	check \
	check-ci \
	check-deep \
	check-deny \
	check-embed \
	check-spelling \
	check-format \
	check-types \
	check-lint \
	check-tests \
	fix \
	fix-ci \
	fix-format \
	fix-lint \
	check-format-oxfmt \
	fix-format-oxfmt \
	check-format-python \
	fix-format-python \
	check-format-rust \
	fix-format-rust \
	check-format-toml \
	fix-format-toml \
	check-types-python \
	check-types-ts \
	check-lint-css \
	fix-lint-css \
	check-lint-html \
	check-lint-ts \
	fix-lint-ts \
	check-lint-markdown \
	fix-lint-markdown \
	check-lint-python \
	fix-lint-python \
	check-lint-rust \
	fix-lint-rust \
	check-lint-toml \
	check-lint-workflows \
	check-tests-linters \
	check-tests-python \
	check-tests-rust \
	check-tests-ui \

check: check-ci check-spelling check-format check-types check-lint check-tests check-embed check-deny

check-ci:
	$(SYSTEM_PYTHON) -m tools.ci.generator --check

check-deep:
	$(CARGO_MIRI_TEST) -p fractal_core -- safe_image:: task_control::
	$(CARGO_MIRI_TEST) $(MIRI_X86_SIMD_CONFIG) -p fractal_engine -- fractals::simd::
	$(CARGO_TEST) --release -p fractal_engine --test deep_oracles --features deep-tests

check-deny: $(CARGO_DENY_SENTINEL)
	$(CARGO_DENY) $(CARGO_DENY_FLAGS) check

check-embed: build-ui
	$(NODE) --test $(UI_ROOT_DIR)/bundle.smoke.test.ts
	$(CLIPPY) -p fractal_server --all-targets --features embed-assets -- -D warnings
	$(CARGO_TEST) -p fractal_server --features embed-assets

check-format: check-format-oxfmt check-format-python check-format-rust check-format-toml

check-types: check-types-python check-types-ts

check-lint: check-lint-css check-lint-html check-lint-ts check-lint-markdown check-lint-python check-lint-rust check-lint-toml check-lint-workflows

check-tests: check-tests-linters check-tests-python check-tests-rust check-tests-ui

fix: fix-ci fix-format fix-lint

fix-ci:
	$(SYSTEM_PYTHON) -m tools.ci.generator

fix-format: fix-format-oxfmt fix-format-python fix-format-rust fix-format-toml

fix-lint: fix-lint-css fix-lint-ts fix-lint-markdown fix-lint-python fix-lint-rust

# Spelling

check-spelling: $(NODE_DEPENDENCIES_SENTINEL)
	$(CSPELL) "**" $(CSPELL_OUTPUT_FLAG)

# Formatting

check-format-oxfmt: $(NODE_DEPENDENCIES_SENTINEL)
	$(OXFMT) . --check

fix-format-oxfmt: $(NODE_DEPENDENCIES_SENTINEL) fix-ci
	$(OXFMT) . --write

check-format-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_FORMAT) . --check $(VERBOSE_FLAG)

fix-format-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_FORMAT) . $(VERBOSE_FLAG)

check-format-rust:
	$(RUST_FORMAT) -- --check $(VERBOSE_FLAG)

fix-format-rust:
	$(RUST_FORMAT) -- $(VERBOSE_FLAG)

check-format-toml: $(VENV_REQUIREMENTS_SENTINEL)
	$(TOMBI_FORMAT) --check $(VERBOSE_FLAG)

fix-format-toml: $(VENV_REQUIREMENTS_SENTINEL)
	$(TOMBI_FORMAT) $(VERBOSE_FLAG)

# Types

check-types-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(BASEDPYRIGHT) $(VERBOSE_FLAG)
	$(BASEDPYRIGHT) -p .agents $(VERBOSE_FLAG)

check-types-ts: $(NODE_DEPENDENCIES_SENTINEL)
	$(TSC) -b $(ALL_TSCONFIG_FILES) $(VERBOSE_FLAG)

# Lint

check-lint-css: $(NODE_DEPENDENCIES_SENTINEL)
	$(STYLELINT) "**/*.css" --ignore-path .gitignore $(STYLELINT_VERBOSE_FLAG)

fix-lint-css: $(NODE_DEPENDENCIES_SENTINEL)
	$(STYLELINT) "**/*.css" --fix --ignore-path .gitignore $(STYLELINT_VERBOSE_FLAG)

check-lint-html: $(NODE_DEPENDENCIES_SENTINEL)
	$(HTML_VALIDATE) . --max-warnings 0

check-lint-ts: $(NODE_DEPENDENCIES_SENTINEL)
	$(OXLINT) .
	$(KNIP)

fix-lint-ts: $(NODE_DEPENDENCIES_SENTINEL)
	$(OXLINT) . --fix

check-lint-markdown: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUMDL_CHECK) . --deny-config-warnings $(VERBOSE_FLAG)
	$(SYSTEM_PYTHON) -m tools.ci.agents_md

fix-lint-markdown: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUMDL_CHECK) . --fix --deny-config-warnings $(VERBOSE_FLAG)

check-lint-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_CHECK) . $(VERBOSE_FLAG)

fix-lint-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_CHECK) . --fix $(VERBOSE_FLAG)

check-lint-rust:
	$(CLIPPY) --workspace --all-targets --features fractal_engine/deep-tests -- -D warnings
	$(CARGO_DOC) --workspace --no-deps --config "build.rustdocflags=['-D','warnings']"

fix-lint-rust:
	$(CLIPPY) --fix --workspace --all-targets --features fractal_engine/deep-tests --allow-dirty --allow-staged

check-lint-toml: $(VENV_REQUIREMENTS_SENTINEL)
	$(TOMBI_LINT) --error-on-warnings $(VERBOSE_FLAG)

check-lint-workflows: $(VENV_REQUIREMENTS_SENTINEL)
	$(ZIZMOR) --offline .github

# Tests

check-tests-linters: $(NODE_DEPENDENCIES_SENTINEL)
	$(NODE) --test "$(LINTERS_ROOT_DIR)/**/*.test.ts"

check-tests-python:
	$(SYSTEM_PYTHON) -m unittest discover -s tools/ci -t . -p "test_*.py" $(UNITTEST_VERBOSE_FLAG)
	$(SYSTEM_PYTHON) -m unittest discover -s tools/launcher -t . -p "test_*.py" $(UNITTEST_VERBOSE_FLAG)
	$(SYSTEM_PYTHON) -m unittest discover -s .agents/skills/git-workflow/scripts -p "test_*.py" $(UNITTEST_VERBOSE_FLAG)
	$(SYSTEM_PYTHON) -m unittest discover -s .agents/skills/review-loop/scripts -t .agents/skills/review-loop/scripts -p "test_*.py" $(UNITTEST_VERBOSE_FLAG)
	$(SYSTEM_PYTHON) -m unittest discover -s .agents/skills/socratic-qa/scripts -p "test_*.py" $(UNITTEST_VERBOSE_FLAG)

check-tests-rust:
	$(CARGO_TEST) --workspace

check-tests-ui: $(NODE_DEPENDENCIES_SENTINEL)
	$(NODE) --test "$(UI_ROOT_DIR)/src/**/*.test.ts"
