# Python 3.15+, `justfile`, Declarative CI, & Toolchain Hygiene

This guide covers standard-library Python 3.15+ scripts, `basedpyright` and `ruff` discipline, CLI
exit/stream conventions, the binary-only `justfile`, and declarative `.github/ci.toml` parity across
`tools/` and `.agents/`.

## 1. Python 3.15+, `uv.lock`, & Zero-`Any` Static Typing

- **Locked Environment & Standalone Hooks:**
  - Pin Python `>= 3.15` and dev-only verification tools (`ruff`, `rumdl`, `tombi`, `zizmor`,
    `basedpyright`, `pytest`, `pytest-xdist`, `hypothesis`) in `pyproject.toml` + `uv.lock`,
    invoking project commands via `uv run --locked ...` and consolidating tool caches under
    `.cache/` (`.cache/{check,cspell,pytest,ruff,rumdl}`). Zero Python packages ship in `S1` runtime
    artifacts.
  - Invoke latency-sensitive standard-library entrypoints (`git_guard.py`, `ask_guard.py`,
    `tools.tasks.check`) via `uv run --no-project --python 3.15 python -S` so site-packages
    discovery is skipped while the pinned Python 3.15 interpreter stays deterministic across
    platforms.
- **Single-Run `"All"` `basedpyright` (`reportAny = "error"`):**
  - Run one root `uv run --locked basedpyright` configured with `"pythonPlatform": "All"`,
    `typeCheckingMode = "strict"`, and `reportAny = "error"` across 100% of production and
    `*_test.py` files.
  - Confine `# pyright: ignore[reportAny]` strictly to the 4 declarative JSON/TOML boundary decoder
    files (`tools/ci/decoders.py`, `host_bridge.py`, `git_guard.py`, `ask_guard.py`), narrowing
    untrusted `json.loads` / `tomllib.loads` payloads immediately into frozen
    `@dataclass(frozen=True)` structures.
  - Subclass `argparse.Namespace` with explicit typed attributes for CLI arguments, type Win32
    console `ctypes` bindings via `typing.Protocol` callables (zero `ctypes.POINTER`), and use
    `Protocol` fakes + `pytest.MonkeyPatch` in tests instead of `unittest.mock.MagicMock`.

## 2. `ruff` Rules, Subprocess Quarantine, & Python Stepdown

- **`100`-Column / `2`-Space `.ruff.toml` & Zero `# noqa`:**
  - Format and lint with `ruff` at `indent-width = 2` and `line-length = 100`, with **zero** inline
    `# noqa` comments anywhere in the repository.
  - Ignore mandatory docstring presence rules (`D100..D107`) to match Six-Rung Rung 4 (no
    boilerplate docstrings on self-explanatory helpers), while keeping `D2*`, `D3*`, and `D4*`
    active so written docstrings stay clean and imperative.
- **Imperative-Shell `S603` / `S607` Subprocess Hygiene:**
  - Keep `S607` (`start-process-with-partial-path`) enforced across 100% of production Python code
    by resolving external executables (`git`, `gh`, `just`, `cargo`) explicitly against `PATH`
    entries while excluding the current working directory (`Path.cwd()`), preventing Trojan binary
    hijacking on Windows and POSIX alike.
  - Scope `S603` `per-file-ignores` strictly to the 12 thin Imperative-Shell subprocess boundary
    modules (`tools/tasks/build_wasm.py`, `tools/tasks/check/cli.py`, `clean.py`, `git_cli.py`,
    `mutants.py`, `package_vsix.py`, `release/cli.py`, `processes.py`, `git_guard.py`, `open_pr.py`,
    `git_diff.py`, and `host_bridge.py`), always passing argument lists with `shell=False`, explicit
    `encoding="utf-8"`, bounded `timeout=` values, stripped `GIT_*` repo environment variables, and
    `--end-of-options` before dynamic Git revision arguments.
- **Module-Load-Aware Public-First & Call-DAG Stepdown (`tarski check --domain=python`):**
  - Keep imports at the top, place public functions and classes (`no` leading `_`) above
    `_`-prefixed module-private helpers (except private constants, base classes, decorators, or
    default-argument helpers evaluated at module definition time, stopping walks at nested `def` /
    `lambda` bodies), order class bodies as `__new__`/`__init__` -> public `@classmethod` factories
    -> regular public/dunder methods -> `_private` methods (`py-constructor-first`), order callers
    above same-tier callees, ban `>= 2` positional `bool` parameters on non-`_` signatures
    (`no-ambiguous-bool-params`; use keyword-only `*` flags) and nested named `def` declarations
    inside production bodies (`no-nested-named-fns`), and keep `if __name__ == "__main__":` strictly
    last (`tarski check --domain=python`).
  - Ban regexes on structured grammars (source code, Markdown, TOML/JSON/YAML, `justfile`, and
    diffs—use `S0` AST/format parsers `ast`, `tokenize`, `tomllib`, `just --dump`, and
    `tools/tarski`), permitting anchored linear-time standard-library `re` patterns strictly on
    pre-tokenized leaf strings in `S0`/`S2`.
- **Canonical Identifier Vocabulary (`tarski` `[naming]` & `cspell` `minWordLength: 3`):**
  - Follow **Scope-Proportional Semantic Compression** (full canonical words at module, class,
    field, parameter, and wide-scope boundaries; compact `i`/`j` indices in `<= 15`-line tight
    loops), enforced mechanically by single-tier `[naming]` in `tarski.toml` (`identifier-subword`
    across Python classes, functions, parameters, type parameters, type aliases, bindings, aliased
    imports, directory segments outside `allowed_directories`, `.py` stems, and repo-owned non-code
    filenames, preserving framework compounds like `tmp_path` and `opt_in`/`opt_out` via
    `allowed_compounds`, plus `filename-reserved-test-segment` banning `_test`/`_tests` in non-test
    filenames while keeping leading `test_*` allowed).
  - Standardize on `config`, `context`, `temp`, `error`, `message`, `buffer`, `source`,
    `destination`, `previous`, `current`, and host idioms (`dir`/`dirs` or `directory`/`directories`
    for filesystem paths—distinct from `direction` in I/O-free math/UI subtrees via
    `[[naming.scoped]]`—plus `cwd`, Python built-in `dict`, `doc`/`docs` for documentation vs.
    `document`/`documents` for parsed files, and `seq` vs. `sequence`), and register accurate domain
    morphology in `tools/dictionaries/*.txt` rather than synonym-dodging `.cspell.json`.

## 3. CLI Streams, `NO_COLOR`, Exit Codes, & `pytest` Isolation

- **`stdout` Data vs. `stderr` Diagnostics & Exit Codes:**
  - Emit structured machine output (`--format=agent-jsonl` or JSON digests) exclusively to
    `sys.stdout.write`, and route human diagnostics/warnings to `sys.stderr.write` or `logging`
    (never `print()`, enforced by `T20`). Use `pathlib.Path` rather than `os.path`.
  - Honor `NO_COLOR` (`os.environ.get("NO_COLOR", "") != ""` disables ANSI escapes regardless of TTY
    state) alongside `stream.isatty()` checks before emitting ANSI color sequences.
  - Return standard CLI exit codes: `0` (clean / success), `1` (verification failure or runtime
    error), and `2` (invalid CLI flags or usage error).
- **Hermetic `pytest` + `Hypothesis` Suites:**
  - Configure `[tool.pytest.ini_options]` with `--import-mode=importlib`, explicit `testpaths`
    covering `tools` and `.agents/skills/*/scripts`, a `0`-byte `tools/__init__.py`, and no
    `__init__.py` inside standalone `.agents/skills/*/scripts/` directories.
  - Strip inherited `GIT_*` environment variables in root `conftest.py` and pass `--no-gpg-sign`
    plus local repo `-c user.name=... -c user.email=...` on temporary test commits so tests never
    read host GPG agents or global Git hooks.

## 4. Binary-Only `justfile`, Declarative CI, & 4-Way Toolchain Parity

- **Cross-OS Binary-Only `justfile` (`cmd.exe /d /c` on Windows):**
  - Set `[windows] set shell := ["cmd.exe", "/d", "/c"]` (`just >= 1.57.0`) for `~3–5 ms` recipe
    startup, and restrict every recipe body line to a single unquoted allowlisted binary (`cargo`,
    `cargo-deny`, `just`, `node`, `npm`, `npx`, `uv`) with double-quoted glob/config arguments—zero
    shell operators (`&&`, `||`, `;`, `|`, `>`), single-quoted globs, `python -c` one-liners, or
    forward-slash `target/release/...` paths. Expose `alias run := run-server-release` and
    `alias run-dev := run-server-dev` with `*args` forwarding (supporting `--no-open` in
    `tools/launcher/dev.py`, while keeping `check-*` and `fix-*` recipes without aliases), route
    `just check` and `just fix` (`--all`, `--explain`, `-j N`) through the content-addressed
    incremental Target-DAG runner in `tools/tasks/check/`, and enforce `doc-command-parity` on
    `just <recipe>` references across `AGENTS.md`, `README.md`, `.agents/**`, `docs/proofs/**`, and
    `docs/style/**`.
  - Route `just clean` and `just clean-all` through
    `uv run --no-project --python 3.15 python -m tools.tasks.clean ...` (preserving
    `tools/tarski/target/` on `just clean` while cleaning `.venv` safely via `sys._base_executable`
    parking on `clean-all` without Windows `[WinError 5]` self-locks).
- **Declarative `project.toml` + `.github/ci.toml` -> `{ci,cache-warm}.yaml` & Exact `X.Y.Z`
  Parity:**
  - Edit `project.toml`, `.github/ci.toml` (plus included `.github/ci-workflows.toml` for
    `[[lanes]]` and `[cache_warm]`), and `tools/ci/template.yaml` (never `.github/workflows/ci.yaml`
    or `.github/workflows/cache-warm.yaml` by hand) and regenerate both workflows via `just fix`.
    Keep fine-grained `[[jobs]]` (1:1 `justfile` command and `[env(...)]` parity verified via
    `just --dump --dump-format json`) decoupled from coarse homogeneous `[[lanes]]` unrolled
    statically per OS (`<lane_id>` on primary Ubuntu, `<lane_id>-<runner_id>` on Windows/macOS) with
    exact-hash `setup-tarski` / `TARSKI_BIN` caching + compiled `.github/workflows/cache-warm.yaml`,
    Target-DAG change detection via `tools/ci/detect.py` (`--no-renames`), per-lane check summaries
    alongside `if: always()` terminal `ci-gate`, and truthy non-zero values first in GitHub Actions
    `&&`/`||` ternaries (`0` is falsy in Actions expressions).
  - Keep exact `X.Y.Z` tool versions synchronized across `mise.toml` + 4-OS `mise.lock`,
    `rust-toolchain.toml` (projected by `tools/ci/config.py` into `RUST_STABLE_TOOLCHAIN` and
    explicit `components`/`targets` for `.github/actions/setup-rust`), `.github/ci.toml` (which
    compiles both `ci.yaml` and `cache-warm.yaml` on `just fix`), and
    `.github/workflows/release.yaml` (carrying `RUST_STABLE_TOOLCHAIN` in `env:`, plus
    `.github/actions/setup-tarski/action.yaml` `actions/cache` SHA parity; see
    `.agents/skills/dependency-upkeep/SKILL.md`).
