"""Unit tests for tools.tasks.mutants diff-scoped Tier-3 mutation audit wrapper."""

import io
import subprocess
from pathlib import Path

import pytest

from tools.ci import config, git_cli
from tools.tasks import mutants


def test_resolve_base_ref_defaults_env_fallback_and_rejects_unsafe_refs() -> None:
  assert mutants.resolve_base_ref(env={}) == "origin/main"
  assert mutants.resolve_base_ref(env={"GITHUB_BASE_REF": "release-1"}) == "origin/release-1"
  assert mutants.resolve_base_ref("HEAD~2", env={"GITHUB_BASE_REF": "main"}) == "HEAD~2"

  for bad in ("", "--evil", "main;rm", "a b"):
    with pytest.raises(ValueError, match="Invalid base Git ref"):
      mutants.resolve_base_ref(bad)
  with pytest.raises(ValueError, match="Invalid base Git ref"):
    mutants.resolve_base_ref(env={"GITHUB_BASE_REF": "bad;ref"})


def test_resolve_jobs_adaptive_bounds_and_override_precedence() -> None:
  assert mutants.resolve_jobs(env={}, cpu_count=1) == 1
  assert mutants.resolve_jobs(env={}, cpu_count=4) == 1
  assert mutants.resolve_jobs(env={}, cpu_count=16) == 4
  assert mutants.resolve_jobs(env={}, cpu_count=64) == 8
  assert mutants.resolve_jobs(env={"CARGO_MUTANTS_JOBS": "6"}, cpu_count=64) == 6
  assert mutants.resolve_jobs("3", env={"CARGO_MUTANTS_JOBS": "6"}, cpu_count=64) == 3

  for bad in ("0", "-2", "abc"):
    with pytest.raises(ValueError, match="Invalid --jobs value"):
      mutants.resolve_jobs(bad, env={})
  with pytest.raises(ValueError, match="Invalid CARGO_MUTANTS_JOBS value"):
    mutants.resolve_jobs(env={"CARGO_MUTANTS_JOBS": "0"})


def test_cli_skips_empty_rust_diff_and_reports_usage_or_missing_binary(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  error = io.StringIO()
  assert mutants.run_cli(["--unknown"], repo_root=tmp_path, error_stream=error) == 2
  assert "Usage:" in error.getvalue()

  bad_jobs_error = io.StringIO()
  assert mutants.run_cli(["--jobs", "0"], repo_root=tmp_path, error_stream=bad_jobs_error) == 1
  assert "Invalid --jobs value" in bad_jobs_error.getvalue()

  def fake_empty_diff(_repo: Path, _base: str) -> str:
    return ""

  monkeypatch.setattr(mutants, "collect_rust_diff", fake_empty_diff)
  out = io.StringIO()
  assert mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, out_stream=out) == 0
  assert "no workspace Rust diff" in out.getvalue()

  def fake_non_empty_diff(_repo: Path, _base: str) -> str:
    return "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n"

  def fake_missing_exe(name: str, **_kwargs: object) -> str:
    if name == "cargo-mutants":
      message = "missing cargo-mutants"
      raise FileNotFoundError(message)
    return "/usr/bin/cargo"

  monkeypatch.setattr(mutants, "collect_rust_diff", fake_non_empty_diff)
  monkeypatch.setattr(git_cli, "resolve_executable", fake_missing_exe)
  missing_error = io.StringIO()
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, error_stream=missing_error) == 1
  )
  assert "Install cargo-mutants locally" in missing_error.getvalue()
  assert "--version" not in missing_error.getvalue()

  ci_dir = tmp_path / ".github"
  ci_dir.mkdir(parents=True, exist_ok=True)
  (ci_dir / "ci.toml").write_text(
    '[toolchains.cargo-mutants]\nwith = { tool = "cargo-mutants@27.1.0" }\n',
    encoding="utf-8",
  )
  pinned_missing_error = io.StringIO()
  assert (
    mutants.run_cli(
      ["--base", "origin/main"], repo_root=tmp_path, error_stream=pinned_missing_error
    )
    == 1
  )
  assert "cargo install --locked cargo-mutants --version 27.1.0" in pinned_missing_error.getvalue()

  def fake_missing_cargo(name: str, **_kwargs: object) -> str:
    message = f"Required executable '{name}' was not found in absolute PATH directories"
    raise FileNotFoundError(message)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_missing_cargo)
  missing_cargo_error = io.StringIO()
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, error_stream=missing_cargo_error)
    == 1
  )
  assert "Install cargo-mutants locally" not in missing_cargo_error.getvalue()


def test_collect_rust_diff_and_run_cargo_mutants_pass_temp_diff_and_map_exit_codes(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  git_calls: list[tuple[str, ...]] = []

  def fake_git_output(_repo: Path, *args: str) -> str:
    git_calls.append(args)
    if args[0] == "merge-base":
      return "abc123\n"
    return "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n+pub fn x() {}\n"

  (tmp_path / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/core", "crates/engine"]\n',
    encoding="utf-8",
  )
  cargo_dir = tmp_path / ".cargo"
  cargo_dir.mkdir(parents=True)
  (cargo_dir / "mutants.toml").write_text('output = "target/mutants.out"\n', encoding="utf-8")
  monkeypatch.setattr(git_cli, "git_check_output", fake_git_output)
  diff_text = mutants.collect_rust_diff(tmp_path, "origin/main")
  assert "+pub fn x() {}" in diff_text
  assert git_calls == [
    ("merge-base", "--end-of-options", "origin/main", "HEAD"),
    (
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--src-prefix=a/",
      "--dst-prefix=b/",
      "--end-of-options",
      "abc123",
      "--",
      ":(glob)crates/core/**/*.rs",
      ":(glob)crates/engine/**/*.rs",
    ),
  ]

  captured_commands: list[list[str]] = []
  captured_diffs: list[str] = []
  next_exit = 0

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(command: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    assert (tmp_path / "target" / "mutants.out").is_dir()
    captured_commands.append(command)
    diff_file = Path(command[command.index("--in-diff") + 1])
    raw_bytes = diff_file.read_bytes()
    assert b"\r\n" not in raw_bytes
    captured_diffs.append(raw_bytes.decode("utf-8"))
    return subprocess.CompletedProcess(command, next_exit)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)

  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=4, error_stream=io.StringIO()) == 0
  assert captured_commands[0][:3] == ["/opt/bin/cargo", "mutants", "--in-diff"]
  assert captured_commands[0][4:] == ["-j", "4", "--jobserver=true"]
  assert captured_diffs == [diff_text]

  next_exit = 2
  fail_error = io.StringIO()
  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=2, error_stream=fail_error) == 1
  assert "exited with code 2" in fail_error.getvalue()


def test_run_cargo_mutants_enforces_pinned_version_parity_with_ci_toml(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  ci_dir = tmp_path / ".github"
  ci_dir.mkdir(parents=True)
  (ci_dir / "ci.toml").write_text(
    '[toolchains.cargo-mutants]\nwith = { tool = "cargo-mutants@27.1.0" }\n',
    encoding="utf-8",
  )
  assert mutants.read_pinned_mutants_version(tmp_path) == "27.1.0"

  reported_version = "cargo-mutants 27.1.0\n"
  invoked_commands: list[list[str]] = []

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(command: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    invoked_commands.append(command)
    if "--version" in command:
      return subprocess.CompletedProcess(command, 0, stdout=reported_version, stderr="")
    return subprocess.CompletedProcess(command, 0)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)

  diff_text = "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n"
  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=2, error_stream=io.StringIO()) == 0
  assert invoked_commands[0] == ["/opt/bin/cargo", "mutants", "--version"]
  assert "--in-diff" in invoked_commands[1]

  reported_version = "cargo-mutants 26.0.0\n"
  with pytest.raises(
    RuntimeError,
    match=r"local '26\.0\.0' != pinned '27\.1\.0'.*--version 27\.1\.0",
  ):
    mutants.run_cargo_mutants(tmp_path, diff_text, jobs=2, error_stream=io.StringIO())


@pytest.mark.live_repo
def test_live_ci_toml_pins_cargo_mutants_version() -> None:
  pinned = mutants.read_pinned_mutants_version(config.REPO_ROOT)
  assert pinned is not None
  parts = pinned.split(".")
  assert len(parts) == 3 and all(p.isascii() and p.isdigit() for p in parts)
