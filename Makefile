# --- Configuration for make ---

# Suppress predefined rules
MAKEFLAGS += --no-builtin-rules
# Clear suffixes
.SUFFIXES:

# --- Helper functions ---

# Return a list of subdirectories in $1 (removes trailing slashes)
list_subdirs = $(patsubst %/,%,$(wildcard $1/*/))

# Return all files matching $2 in $1 and all subdirectories
_find_files = $(wildcard $1/$2) $(foreach d,$(call list_subdirs,$1),$(call _find_files,$d,$2))

# Return all files matching $2 in $1 and all subdirectories (removes leading and trailing whitespace)
find_files = $(strip $(call _find_files,$1,$2))

# --- Files and Directories ---

## node.js - npm

NODE_MODULES_DIR := node_modules
NODE_MANIFEST_FILES := \
	package-lock.json \
	package.json \

TSCONFIG_FILE := tsconfig.base.json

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

## fractal_explorer

SERVER_ROOT_DIR := fractal_explorer
SERVER_SRC_DIR := $(SERVER_ROOT_DIR)/src
SERVER_TARGET_DIR := target

SERVER_DEBUG_BINARY_FILE := $(SERVER_TARGET_DIR)/debug/fractal_explorer$(EXE_EXT)
SERVER_RELEASE_BINARY_FILE := $(SERVER_TARGET_DIR)/release/fractal_explorer$(EXE_EXT)

SERVER_SRC_FILES := $(call find_files,$(SERVER_SRC_DIR),*)

SERVER_CARGO_MANIFEST_FILES := \
	Cargo.lock \
	Cargo.toml \
	$(SERVER_ROOT_DIR)/Cargo.toml \

## fractal-explorer-ui

UI_ROOT_DIR := fractal-explorer-ui
UI_NODE_MODULES_DIR := $(UI_ROOT_DIR)/node_modules

UI_TSCONFIG_FILE := $(UI_ROOT_DIR)/tsconfig.json
UI_NODE_TSCONFIG_FILE := $(UI_ROOT_DIR)/tsconfig.node.json
UI_BUILD_CONFIG_FILES := \
	$(UI_ROOT_DIR)/vite.config.ts \
	$(TSCONFIG_FILE) \
	$(UI_TSCONFIG_FILE) \
	$(UI_NODE_TSCONFIG_FILE) \

UI_SRC_DIR := $(UI_ROOT_DIR)/src
UI_SRC_FILES := \
	$(UI_ROOT_DIR)/index.html \
	$(call find_files,$(UI_SRC_DIR),*) \

UI_DIST_DIR := $(UI_ROOT_DIR)/dist
UI_DIST_INDEX_FILE := $(UI_DIST_DIR)/index.html

## tools/linters

LINTERS_ROOT_DIR := tools/linters
LINTERS_TSCONFIG_FILE := $(LINTERS_ROOT_DIR)/tsconfig.json
LINTERS_SRC_FILES := $(call find_files,$(LINTERS_ROOT_DIR),*.ts)
LINTERS_DIST_DIR := $(LINTERS_ROOT_DIR)/dist
LINTERS_BUILD_SENTINEL := $(LINTERS_DIST_DIR)/.make.linters-built

# --- Commands and Flags ---

## General

RM := $(SYSTEM_PYTHON) -c "import pathlib, shutil, sys; \
	[shutil.rmtree(p, True) if pathlib.Path(p).is_dir() else pathlib.Path(p).unlink(True) for p in sys.argv[1:]]"
TOUCH := $(SYSTEM_PYTHON) -c "import pathlib, sys; \
	[(pathlib.Path(p).parent.mkdir(parents=True, exist_ok=True), pathlib.Path(p).touch()) for p in sys.argv[1:]]"

## Node.js - npm

NPM_INSTALL := npm install
NODE := node
NPX := npx
TSC := $(NPX) tsc
VITE := $(NPX) vite

## Rust

CARGO := cargo
CARGO_BUILD := $(CARGO) build
CARGO_TEST := $(CARGO) test

## Linting and Formatting

CSPELL := $(NPX) cspell
HTML_VALIDATE := $(NPX) html-validate
OXFMT := $(NPX) oxfmt
OXLINT := $(NPX) oxlint
STYLELINT := $(NPX) stylelint
CLIPPY := $(CARGO) clippy
RUST_FMT := $(CARGO) +nightly fmt
BASEDPYRIGHT := $(VENV_BIN_DIR)/basedpyright$(EXE_EXT)
RUFF := $(VENV_BIN_DIR)/ruff$(EXE_EXT)
RUFF_FORMAT := $(RUFF) format
RUFF_CHECK := $(RUFF) check
RUMDL := $(VENV_BIN_DIR)/rumdl$(EXE_EXT)
RUMDL_CHECK := $(RUMDL) check
TOMBI := $(VENV_BIN_DIR)/tombi$(EXE_EXT)
TOMBI_FMT := $(TOMBI) format
TOMBI_LINT := $(TOMBI) lint

VERBOSE_FLAG := --verbose
STYLELINT_VERBOSE_FLAG := --formatter verbose

# --- Rules ---

## General

.DEFAULT_GOAL := help

.PHONY: \
	help \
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
	@echo "  clean                  - Remove build artifacts"
	@echo "  clean-all              - Remove build artifacts and dependencies (node_modules, .venv)"
	@echo ""
	@echo "Server (Rust):"
	@echo "  run-server-release     - Run server in release mode"
	@echo "  run-server-dev         - Run server with HMR"
	@echo ""
	@echo "Checks & Linting:"
	@echo "  check                  - Run all checks (spelling, format, types, lint, tests)"
	@echo "  fix                    - Auto-fix formatting and linting issues"

clean-all: clean
	$(RM) $(VENV_DIR)
	$(RM) $(NODE_MODULES_DIR)
	$(RM) $(UI_NODE_MODULES_DIR)

clean:
	cargo clean
	$(TSC) -b $(UI_TSCONFIG_FILE) $(UI_NODE_TSCONFIG_FILE) $(LINTERS_TSCONFIG_FILE) --clean
	$(RM) $(UI_DIST_DIR)
	$(RM) $(LINTERS_DIST_DIR)

## Server

.PHONY: \
	run-server-release \
	run-server-dev \
	build-server-release \
	build-server-dev \

run-server-release: $(SERVER_RELEASE_BINARY_FILE) $(VENV_REQUIREMENTS_SENTINEL)
	$(VENV_PYTHON) -m tools.launcher.release

run-server-dev: $(SERVER_DEBUG_BINARY_FILE) $(VENV_REQUIREMENTS_SENTINEL)
	$(VENV_PYTHON) -m tools.launcher.dev

build-server-release: $(SERVER_RELEASE_BINARY_FILE)

build-server-dev: $(SERVER_DEBUG_BINARY_FILE)

$(SERVER_RELEASE_BINARY_FILE): $(UI_DIST_INDEX_FILE) $(SERVER_SRC_FILES) $(SERVER_CARGO_MANIFEST_FILES)
	$(CARGO_BUILD) --release

# Do not depend on the UI_DIST_INDEX_FILE in debug mode; instead, depend on vite to serve the files with HMR.
$(SERVER_DEBUG_BINARY_FILE): $(SERVER_SRC_FILES) $(SERVER_CARGO_MANIFEST_FILES)
	$(CARGO_BUILD)

## UI

$(UI_DIST_INDEX_FILE): $(NODE_DEPENDENCIES_SENTINEL) $(UI_SRC_FILES) $(UI_BUILD_CONFIG_FILES)
	$(TSC) -b $(UI_TSCONFIG_FILE)
	$(VITE) build $(UI_ROOT_DIR)

## Development

### Node modules

$(NODE_DEPENDENCIES_SENTINEL): $(NODE_MANIFEST_FILES)
	$(NPM_INSTALL)
	$(TOUCH) $(NODE_DEPENDENCIES_SENTINEL)

### Custom TypeScript linters

$(LINTERS_BUILD_SENTINEL): $(NODE_DEPENDENCIES_SENTINEL) $(TSCONFIG_FILE) $(LINTERS_TSCONFIG_FILE) $(LINTERS_SRC_FILES)
	$(TSC) -b $(LINTERS_TSCONFIG_FILE)
	$(TOUCH) $(LINTERS_BUILD_SENTINEL)

### Python venv

$(VENV_REQUIREMENTS_SENTINEL): $(VENV_PIP_SENTINEL) $(VENV_REQUIREMENTS_DEV_FILE)
	$(VENV_PIP) install -r $(VENV_REQUIREMENTS_DEV_FILE)
	$(TOUCH) $(VENV_REQUIREMENTS_SENTINEL)

$(VENV_PIP_SENTINEL): $(VENV_PYTHON)
	$(VENV_PYTHON) -m pip install --upgrade pip
	$(TOUCH) $(VENV_PIP_SENTINEL)

$(VENV_PYTHON):
	$(SYSTEM_PYTHON) -m venv $(VENV_DIR)

### Checks and Fixes

.PHONY: \
	check \
	check-spelling \
	check-format \
	check-types \
	check-lint \
	check-test \
	fix \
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
	check-test-linters \
	check-test-rs \

check: check-spelling check-format check-types check-lint check-test

check-format: check-format-oxfmt check-format-python check-format-rust check-format-toml

check-types: check-types-python check-types-ts

check-lint: check-lint-css check-lint-html check-lint-ts check-lint-markdown check-lint-python check-lint-rust check-lint-toml

check-test: check-test-rs check-test-linters

fix: fix-format fix-lint

fix-format: fix-format-oxfmt fix-format-python fix-format-rust fix-format-toml

fix-lint: fix-lint-css fix-lint-ts fix-lint-markdown fix-lint-python fix-lint-rust

# Spelling

check-spelling: $(NODE_DEPENDENCIES_SENTINEL)
	$(CSPELL) "**" $(VERBOSE_FLAG)

# Formatting

check-format-oxfmt: $(NODE_DEPENDENCIES_SENTINEL)
	$(OXFMT) . --check

fix-format-oxfmt: $(NODE_DEPENDENCIES_SENTINEL)
	$(OXFMT) . --write

check-format-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_FORMAT) . --check $(VERBOSE_FLAG)

fix-format-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_FORMAT) . $(VERBOSE_FLAG)

check-format-rust:
	$(RUST_FMT) -- --check $(VERBOSE_FLAG)

fix-format-rust:
	$(RUST_FMT) -- $(VERBOSE_FLAG)

check-format-toml: $(VENV_REQUIREMENTS_SENTINEL)
	$(TOMBI_FMT) --check $(VERBOSE_FLAG)

fix-format-toml: $(VENV_REQUIREMENTS_SENTINEL)
	$(TOMBI_FMT) $(VERBOSE_FLAG)

# Types

check-types-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(BASEDPYRIGHT) . $(VERBOSE_FLAG)

check-types-ts: $(LINTERS_BUILD_SENTINEL)
	$(TSC) -b $(UI_TSCONFIG_FILE) $(UI_NODE_TSCONFIG_FILE) $(VERBOSE_FLAG)

# Lint

check-lint-css: $(NODE_DEPENDENCIES_SENTINEL)
	$(STYLELINT) "**/*.css" --ignore-path .gitignore $(STYLELINT_VERBOSE_FLAG)

fix-lint-css: $(NODE_DEPENDENCIES_SENTINEL)
	$(STYLELINT) "**/*.css" --fix --ignore-path .gitignore $(STYLELINT_VERBOSE_FLAG)

check-lint-html: $(LINTERS_BUILD_SENTINEL)
	$(HTML_VALIDATE) . --max-warnings 0

check-lint-ts: $(LINTERS_BUILD_SENTINEL)
	$(OXLINT) .

fix-lint-ts: $(LINTERS_BUILD_SENTINEL)
	$(OXLINT) . --fix

check-lint-markdown: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUMDL_CHECK) . --deny-config-warnings $(VERBOSE_FLAG)

fix-lint-markdown: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUMDL_CHECK) . --fix --deny-config-warnings $(VERBOSE_FLAG)

check-lint-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_CHECK) . $(VERBOSE_FLAG)

fix-lint-python: $(VENV_REQUIREMENTS_SENTINEL)
	$(RUFF_CHECK) . --fix $(VERBOSE_FLAG)

check-lint-rust:
	$(CLIPPY) -- -D warnings

fix-lint-rust:
	$(CLIPPY) --fix --allow-dirty --allow-staged

check-lint-toml: $(VENV_REQUIREMENTS_SENTINEL)
	$(TOMBI_LINT) --error-on-warnings $(VERBOSE_FLAG)

# Tests

check-test-linters: $(LINTERS_BUILD_SENTINEL)
	$(NODE) --test "$(LINTERS_DIST_DIR)/**/*.test.js"

check-test-rs:
	$(CARGO_TEST)
