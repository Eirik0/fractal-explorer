"""Unit tests for the concurrent incremental Target-DAG executor in `tools.tasks.check.cli`."""

import io
import json
import os
import subprocess
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path

import pytest

from tools.tasks.check import cli


class _SyntheticRunner:
  def __init__(self, repo_root: Path) -> None:
    self.repo_root = repo_root
    self.calls: list[tuple[str, ...]] = []
    self.fail_substring: str | None = None
    self.raise_substring: str | None = None
    self.clippy_json_responses: list[tuple[int, str]] = []
    self.mutate_file: tuple[str, str] | None = None
    self.generate_file_on_ci_fix: tuple[str, str] | None = None

  def __call__(
    self,
    argv: Sequence[str],
    *,
    repo_root: Path,
    env: Mapping[str, str] | None = None,
    timeout: float = 900.0,
  ) -> cli.CommandResult:
    _ = (env, timeout)
    argv_tuple = tuple(argv)
    self.calls.append(argv_tuple)
    joined = " ".join(argv_tuple)
    if self.raise_substring is not None and self.raise_substring in joined:
      raise subprocess.TimeoutExpired(list(argv_tuple), timeout=1.0)
    if self.fail_substring is not None and self.fail_substring in joined:
      return cli.CommandResult(1, "", f"simulated failure: {joined}")
    self._materialize_artifacts(argv_tuple, joined, repo_root)
    if "--message-format=json" in argv_tuple:
      if "--manifest-path" not in argv_tuple and self.clippy_json_responses:
        exit_code, payload = self.clippy_json_responses.pop(0)
        return cli.CommandResult(exit_code, payload, "")
      return cli.CommandResult(0, "", "")
    return cli.CommandResult(0, "", "")

  def _materialize_artifacts(
    self, argv_tuple: tuple[str, ...], joined: str, repo_root: Path
  ) -> None:
    if "--bin" in argv_tuple and "tarski" in argv_tuple:
      tarski_bin = repo_root / "tools" / "tarski" / "target" / "debug" / _tarski_exe_name()
      tarski_bin.parent.mkdir(parents=True, exist_ok=True)
      tarski_bin.write_text("binary", encoding="utf-8")
    if "tools/vscode-tarski/tsconfig.json" in joined:
      extension_file = repo_root / "target" / "vscode-tarski" / "dist" / "extension.js"
      extension_file.parent.mkdir(parents=True, exist_ok=True)
      extension_file.write_text("export {};\n", encoding="utf-8")
    if "package_vsix" in joined:
      vsix = repo_root / "target" / "vscode-tarski" / "ext-0.1.0.vsix"
      vsix.parent.mkdir(parents=True, exist_ok=True)
      vsix.write_bytes(b"vsix")
    if (
      self.generate_file_on_ci_fix is not None
      and "tools.ci.generator" in argv_tuple
      and "--check" not in argv_tuple
    ):
      relative_path, content = self.generate_file_on_ci_fix
      out = self.repo_root / relative_path
      out.parent.mkdir(parents=True, exist_ok=True)
      out.write_text(content, encoding="utf-8")
    if self.mutate_file is not None and "oxlint" in joined and "--fix" in argv_tuple:
      relative_path, new_content = self.mutate_file
      (self.repo_root / relative_path).write_text(new_content, encoding="utf-8")


def _tarski_exe_name() -> str:
  return "tarski.exe" if os.name == "nt" else "tarski"


def _seed_synthetic_repo(repo: Path) -> None:
  (repo / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (repo / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: n\n", encoding="utf-8"
  )
  (repo / "tools" / "tarski" / "src").mkdir(parents=True)
  (repo / "tools" / "tarski" / "Cargo.toml").write_text(
    '[package]\nname = "tarski"\n', encoding="utf-8"
  )
  (repo / "tools" / "tarski" / "src" / "main.rs").write_text("fn main() {}\n", encoding="utf-8")
  (repo / "tools" / "vscode-tarski").mkdir(parents=True)
  (repo / "tools" / "vscode-tarski" / "package.json").write_text("{}\n", encoding="utf-8")
  (repo / "web").mkdir()
  (repo / "web" / "app.ts").write_text("export const x = 1;\n", encoding="utf-8")
  (repo / "web" / "styles.css").write_text("body { margin: 0; }\n", encoding="utf-8")
  (repo / "crates" / "core_pkg" / "src").mkdir(parents=True)
  (repo / "crates" / "core_pkg" / "src" / "lib.rs").write_text("pub fn f() {}\n", encoding="utf-8")
  (repo / "pyproject.toml").write_text("[project]\nname = 'x'\n", encoding="utf-8")
  (repo / "uv.lock").write_text("version = 1\n", encoding="utf-8")
  (repo / "tarski.toml").write_text("# cfg\n", encoding="utf-8")

  (repo / "project.toml").write_text(
    """
[project]
name = "demo"

[[targets]]
id = "cfg"
stratum = "s0"
paths = [".github/**", "project.toml", "pyproject.toml", "tarski.toml", "uv.lock"]

[[targets]]
id = "tarski"
stratum = "s0"
paths = ["tools/tarski/**"]

[[targets]]
id = "vscode-tarski"
stratum = "s0"
paths = ["tools/vscode-tarski/**"]

[[targets]]
id = "web"
stratum = "s1"
paths = ["web/**"]

[[targets]]
id = "core-pkg"
stratum = "s1"
paths = ["crates/core_pkg/**"]
""".lstrip(),
    encoding="utf-8",
  )

  (repo / ".github" / "ci.toml").write_text(
    """
name = "CI"
always_trigger_paths = [".github/ci.toml", "project.toml", "tarski.toml"]

[env]
CARGO_TERM_COLOR = "always"
RUST_NIGHTLY_TOOLCHAIN = "nightly-2026-12-03"

[toolchains.node]
name = "Node"
uses = "$/.github/actions/setup-node"

[[matrix_os]]
name = "ubuntu"
os = "ubuntu-latest"

[[jobs]]
id = "check-spelling"
emoji = "S"
toolchains = ["node"]
targets = ["*"]
step_name = "Spell"
run = ['npx cspell "**" --no-progress --cache --cache-location .cache/cspell']

[[jobs]]
id = "check-format-oxfmt"
emoji = "F"
toolchains = ["node"]
targets = ["*"]
filter_globs = ["**/*.css", "**/*.ts", "**/*.yaml"]
step_name = "Fmt"
run = ["npx oxfmt . --check"]

[[jobs]]
id = "check-tarski"
emoji = "T"
toolchains = ["node"]
produces_tool = "tarski"
targets = ["tarski"]
step_name = "Tarski"
run = ["cargo build --locked --manifest-path tools/tarski/Cargo.toml --bin tarski"]

[[jobs]]
id = "check-architecture"
emoji = "A"
toolchains = []
tool_deps = ["tarski"]
targets = ["*"]
step_name = "Arch"
run = ["./tools/tarski/target/debug/tarski check --domain=topology,proofs"]

[[jobs]]
id = "check-lint-css"
emoji = "C"
toolchains = []
tool_deps = ["tarski"]
targets = ["*"]
filter_globs = ["**/*.css"]
step_name = "CSS"
run = ["./tools/tarski/target/debug/tarski check --domain=css"]

[[jobs]]
id = "check-lint-ts"
emoji = "L"
toolchains = ["node"]
tool_deps = ["tarski"]
targets = ["*"]
filter_globs = ["**/*.ts"]
step_name = "TS"
run = ["npx oxlint .", "./tools/tarski/target/debug/tarski check --domain=ts"]

[[jobs]]
id = "check-types-ts"
emoji = "Y"
toolchains = ["node"]
targets = ["*"]
filter_globs = ["**/*.ts"]
step_name = "TSC"
run = ["npx tsc -b tools/vscode-tarski/tsconfig.json"]

[[jobs]]
id = "check-tests-vsix"
emoji = "V"
toolchains = ["node"]
job_deps = ["check-types-ts"]
targets = ["vscode-tarski"]
step_name = "VSIX"
run = [
  "npx tsc -b tools/vscode-tarski/tsconfig.json",
  "uv run --locked python -m tools.tasks.package_vsix --verify",
]

[[jobs]]
id = "check-lint-rust"
emoji = "R"
toolchains = ["node"]
targets = ["core-pkg"]
step_name = "Clippy"
run = ["cargo clippy --locked --workspace --all-targets --features other_pkg/deep -- -D warnings"]

[[jobs]]
id = "check-miri"
emoji = "M"
tier = "deep"
toolchains = ["node"]
targets = ["core-pkg"]
step_name = "Miri"
run = ["cargo +nightly-2026-12-03 miri test --locked --lib -p core_pkg"]

[[jobs]]
id = "check-deep-native"
emoji = "D"
tier = "deep"
toolchains = ["node"]
tool_deps = ["tarski"]
targets = ["core-pkg"]
step_name = "DeepNative"
run = ["./tools/tarski/target/debug/tarski check-symbols target/bin"]

[[lanes]]
id = "s0-tarski"
emoji = "T"
runners = ["ubuntu"]
checks = ["check-tarski"]

[[lanes]]
id = "tarski"
emoji = "A"
runners = ["ubuntu"]
checks = ["check-architecture", "check-lint-css", "check-lint-ts", "check-deep-native"]

[[lanes]]
id = "all"
emoji = "B"
runners = ["ubuntu"]
checks = [
  "check-spelling",
  "check-format-oxfmt",
  "check-types-ts",
  "check-tests-vsix",
  "check-lint-rust",
  "check-miri",
]
""".lstrip(),
    encoding="utf-8",
  )


def test_parse_cli_args_and_sanitized_subprocess_env(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  options = cli.parse_cli_args(["check", "--all", "--explain", "-j", "3", "--root", str(tmp_path)])
  assert options is not None
  assert options.mode == "check"
  assert options.run_all is True
  assert options.explain is True
  assert options.jobs == 3
  assert options.repo_root == tmp_path.resolve()

  assert cli.parse_cli_args(["deep"]) is not None
  assert cli.parse_cli_args(["fix"]) is not None
  assert cli.parse_cli_args(["fix-lint-rust", "--jobs", "1"]) is not None
  assert cli.parse_cli_args([]) is None
  assert cli.parse_cli_args(["unknown-mode"]) is None
  assert cli.parse_cli_args(["check", "-j", "0"]) is None
  assert cli.parse_cli_args(["check", "-j", "abc"]) is None
  assert cli.parse_cli_args(["check", "--root", ""]) is None
  assert cli.parse_cli_args(["check", "--bogus"]) is None

  error_buffer = io.StringIO()
  assert cli.run_cli(["--bogus"], error_stream=error_buffer) == 2
  assert "Usage:" in error_buffer.getvalue()

  monkeypatch.setenv("GIT_DIR", str(tmp_path / ".git"))
  monkeypatch.setenv("GIT_INDEX_FILE", str(tmp_path / "index"))
  result = cli.run_process(
    [sys.executable, "-c", "import os, sys; sys.stdout.write(os.environ.get('GIT_DIR', 'CLEAN'))"],
    repo_root=tmp_path,
  )
  assert result.returncode == 0
  assert result.stdout == "CLEAN"


def test_run_cli_incremental_check_runs_prebuilt_tarski_per_job_and_invalidates_by_domain(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = tmp_path / "space repo"
  _seed_synthetic_repo(repo)
  runner = _SyntheticRunner(repo)
  monkeypatch.delenv("CI", raising=False)
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  monkeypatch.setattr(cli, "run_process", runner)

  error1 = io.StringIO()
  assert cli.run_cli(["check", "--explain", "-j", "1"], repo_root=repo, error_stream=error1) == 0
  assert "0 cached" in error1.getvalue()
  domain_flags = sorted(token for c in runner.calls for token in c if token.startswith("--domain="))
  assert domain_flags == ["--domain=css", "--domain=topology,proofs", "--domain=ts"]
  tsc_calls = [c for c in runner.calls if "tools/vscode-tarski/tsconfig.json" in c]
  assert len(tsc_calls) == 1

  # Second run without changes is a 100% cache hit with zero spawned processes.
  runner.calls.clear()
  error2 = io.StringIO()
  assert cli.run_cli(["check", "--explain"], repo_root=repo, error_stream=error2) == 0
  assert runner.calls == []
  assert "check: 0 ran," in error2.getvalue()

  # Edit only a CSS file: invalidates spelling, oxfmt, architecture, and css (NOT ts, tarski, rust).
  (repo / "web" / "styles.css").write_text("body { margin: 1px; }\n", encoding="utf-8")
  runner.calls.clear()
  error3 = io.StringIO()
  assert cli.run_cli(["check", "--explain"], repo_root=repo, error_stream=error3) == 0
  css_domains = sorted(token for c in runner.calls for token in c if token.startswith("--domain="))
  assert css_domains == ["--domain=css", "--domain=topology,proofs"]
  assert not any("oxlint" in c for c in runner.calls)
  assert not any("clippy" in c for c in runner.calls)
  assert "changed: web/styles.css" in error3.getvalue()

  # Edit a VSIX-only non-TS file: check-types-ts hits cache, so check-tests-vsix MUST run tsc -b!
  (repo / "tools" / "vscode-tarski" / "package.json").write_text(
    '{"name": "ext", "version": "0.1.0"}\n', encoding="utf-8"
  )
  runner.calls.clear()
  assert cli.run_cli(["check"], repo_root=repo, error_stream=io.StringIO()) == 0
  vsix_only_tsc = [c for c in runner.calls if "tools/vscode-tarski/tsconfig.json" in c]
  assert len(vsix_only_tsc) == 1


def test_run_cli_deep_mode_auto_builds_missing_tarski_and_preserves_tier1_cache(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = tmp_path / "deep repo"
  _seed_synthetic_repo(repo)
  runner = _SyntheticRunner(repo)
  monkeypatch.delenv("CI", raising=False)
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  monkeypatch.setattr(cli, "run_process", runner)

  tarski_bin = repo / "tools" / "tarski" / "target" / "debug" / _tarski_exe_name()
  assert not tarski_bin.exists()

  deep_error1 = io.StringIO()
  assert (
    cli.run_cli(["deep", "--explain", "-j", "1"], repo_root=repo, error_stream=deep_error1) == 0
  )
  assert "deep: 2 ran, 0 cached" in deep_error1.getvalue()
  assert tarski_bin.is_file()
  assert any("--bin" in c and "tarski" in c for c in runner.calls)
  assert any("miri" in c for c in runner.calls)
  assert any("check-symbols" in c for c in runner.calls)

  runner.calls.clear()
  deep_error2 = io.StringIO()
  assert cli.run_cli(["deep"], repo_root=repo, error_stream=deep_error2) == 0
  assert runner.calls == []
  assert "deep: 0 ran, 2 cached" in deep_error2.getvalue()

  # Running deep after check must not evict Tier-1 expected_outputs from shared _files.json.
  assert cli.run_cli(["check", "-j", "1"], repo_root=repo, error_stream=io.StringIO()) == 0
  files_cache_path = repo / ".cache" / "check" / "_files.json"
  tarski_key = f"tools/tarski/target/debug/{_tarski_exe_name()}"
  assert tarski_key in json.loads(files_cache_path.read_text(encoding="utf-8"))["files"]
  runner.calls.clear()
  assert cli.run_cli(["deep"], repo_root=repo, error_stream=io.StringIO()) == 0
  assert tarski_key in json.loads(files_cache_path.read_text(encoding="utf-8"))["files"]
  assert cli.run_cli(["check"], repo_root=repo, error_stream=io.StringIO()) == 0
  assert runner.calls == []


def test_run_cli_expected_output_digests_run_all_and_ci_bypass(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = tmp_path / "repo"
  _seed_synthetic_repo(repo)
  runner = _SyntheticRunner(repo)
  monkeypatch.delenv("CI", raising=False)
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  monkeypatch.setattr(cli, "run_process", runner)
  assert cli.run_cli(["check"], repo_root=repo, error_stream=io.StringIO()) == 0

  # Out-of-band overwrite of tarski binary invalidates check-tarski via output digest check.
  tarski_bin = repo / "tools" / "tarski" / "target" / "debug" / _tarski_exe_name()
  tarski_bin.write_text("stale-branch-binary", encoding="utf-8")
  runner.calls.clear()
  stale_error = io.StringIO()
  assert cli.run_cli(["check", "--explain"], repo_root=repo, error_stream=stale_error) == 0
  assert "stale output:" in stale_error.getvalue()
  assert len(runner.calls) == 1
  assert "--bin" in runner.calls[0]

  # Deleting prebuilt tarski binary invalidates check-tarski via missing output precondition.
  tarski_bin.unlink()
  runner.calls.clear()
  error4 = io.StringIO()
  assert cli.run_cli(["check", "--explain"], repo_root=repo, error_stream=error4) == 0
  assert "missing output:" in error4.getvalue()
  assert len(runner.calls) == 1

  # `--all` appends `--cache-reset` to cspell at runtime without polluting the saved stamp digest.
  runner.calls.clear()
  assert cli.run_cli(["check", "--all"], repo_root=repo, error_stream=io.StringIO()) == 0
  cspell_all = [c for c in runner.calls if "cspell" in c]
  assert len(cspell_all) == 1
  assert "--cache-reset" in cspell_all[0]
  runner.calls.clear()
  assert cli.run_cli(["check"], repo_root=repo, error_stream=io.StringIO()) == 0
  assert runner.calls == []

  # `CI=1` bypasses stamp hits without failing.
  monkeypatch.setenv("CI", "1")
  assert cli.run_cli(["check"], repo_root=repo, error_stream=io.StringIO()) == 0
  assert len(runner.calls) > 0


def test_run_cli_failure_and_timeout_delete_stamps_and_skip_dependents(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = tmp_path / "repo"
  _seed_synthetic_repo(repo)
  runner = _SyntheticRunner(repo)
  monkeypatch.delenv("CI", raising=False)
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.setattr(cli, "run_process", runner)

  assert cli.run_cli(["check"], repo_root=repo, error_stream=io.StringIO()) == 0
  assert (repo / ".cache/check/check-types-ts.json").is_file()
  assert (repo / ".cache/check/check-tests-vsix.json").is_file()

  # TimeoutExpired on `--all` deletes pre-existing passing stamps on the failed subgraph only.
  runner.raise_substring = "tsconfig.json"
  runner.calls.clear()
  timeout_error = io.StringIO()
  assert cli.run_cli(["check", "--all", "-j", "1"], repo_root=repo, error_stream=timeout_error) == 1
  assert "FAILED" in timeout_error.getvalue()
  assert not (repo / ".cache/check/check-types-ts.json").exists()
  assert not (repo / ".cache/check/check-tests-vsix.json").exists()
  assert (repo / ".cache/check/check-lint-css.json").is_file()
  assert (repo / ".cache/check/check-architecture.json").is_file()
  assert not any("package_vsix" in " ".join(c) for c in runner.calls)

  runner.raise_substring = None
  assert cli.run_cli(["check"], repo_root=repo, error_stream=io.StringIO()) == 0

  (repo / "tools" / "tarski" / "src" / "main.rs").write_text(
    "fn main() { let _ = 1; }\n", encoding="utf-8"
  )
  runner.fail_substring = "--bin tarski"
  runner.calls.clear()
  error_buffer = io.StringIO()
  assert cli.run_cli(["check", "-j", "1"], repo_root=repo, error_stream=error_buffer) == 1
  assert "simulated failure:" in error_buffer.getvalue()
  assert not (repo / ".cache/check/check-tarski.json").exists()
  assert not (repo / ".cache/check/check-architecture.json").exists()


def test_run_cli_fix_stage1_generation_feature_scoping_and_postfix_verification(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = tmp_path / "repo"
  _seed_synthetic_repo(repo)
  runner = _SyntheticRunner(repo)
  runner.generate_file_on_ci_fix = (".github/workflows/ci.yaml", "name: CI\n")
  runner.mutate_file = ("web/app.ts", "export const x = 9;\n")
  machine_fix_message = json.dumps(
    {
      "reason": "compiler-message",
      "package_id": "path+file:///repo/crates/core_pkg#0.1.0",
      "message": {
        "level": "warning",
        "rendered": "warning: auto-fixable\n",
        "spans": [{"suggestion_applicability": "MachineApplicable"}],
        "children": [],
      },
    }
  )
  # Check 1 finds MachineApplicable fix on core_pkg; post-fix Check 2 passes cleanly.
  runner.clippy_json_responses = [(0, machine_fix_message), (0, "")]
  monkeypatch.delenv("CI", raising=False)
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.setattr(cli, "run_process", runner)

  error1 = io.StringIO()
  assert cli.run_cli(["fix", "-j", "2"], repo_root=repo, error_stream=error1) == 0
  assert (repo / ".github/workflows/ci.yaml").is_file()
  assert (repo / "web" / "app.ts").read_text(encoding="utf-8") == "export const x = 9;\n"
  clippy_fix_calls = [c for c in runner.calls if "--fix" in c and "clippy" in c]
  assert len(clippy_fix_calls) == 1
  assert "--features" not in clippy_fix_calls[0]
  assert (
    clippy_fix_calls[0][clippy_fix_calls[0].index("-p")],
    clippy_fix_calls[0][clippy_fix_calls[0].index("-p") + 1],
  ) == ("-p", "core_pkg")

  # Immediate second `fix` run must be a 0-command cache hit (including Stage-1 generated ci.yaml!).
  runner.calls.clear()
  error2 = io.StringIO()
  assert cli.run_cli(["fix", "--explain"], repo_root=repo, error_stream=error2) == 0
  assert runner.calls == []
  assert "fix: 0 ran," in error2.getvalue()

  # Unfixable residual error after `--fix` must fail and withhold the stamp.
  (repo / "crates" / "core_pkg" / "src" / "lib.rs").write_text(
    "pub fn bad() {}\n", encoding="utf-8"
  )
  unfixable_message = json.dumps(
    {
      "reason": "compiler-message",
      "package_id": "path+file:///repo/crates/core_pkg#0.1.0",
      "message": {
        "level": "error",
        "rendered": "error: residual unfixable error\n",
        "spans": [{"suggestion_applicability": "Unspecified"}],
        "children": [],
      },
    }
  )
  runner.clippy_json_responses = [(1, machine_fix_message), (1, unfixable_message)]
  error3 = io.StringIO()
  assert cli.run_cli(["fix-lint-rust"], repo_root=repo, error_stream=error3) == 1
  assert "error: residual unfixable error" in error3.getvalue()
  assert not (repo / ".cache/check/fix-lint-rust-s1.json").exists()
