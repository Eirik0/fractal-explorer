"""Unit tests for tools.tasks.mutants diff-scoped Tier-3 mutation audit wrapper."""

import io
import subprocess
from pathlib import Path

import pytest

from tools.ci import git_cli
from tools.tasks import mutants


def test_resolve_base_ref_prefers_override_then_ci_or_github_env_then_origin_main(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  monkeypatch.delenv("CI_BASE_REF", raising=False)
  monkeypatch.delenv("GITHUB_BASE_REF", raising=False)
  assert mutants.resolve_base_ref() == "origin/main"

  monkeypatch.setenv("GITHUB_BASE_REF", "release-0.2")
  assert mutants.resolve_base_ref() == "origin/release-0.2"
  monkeypatch.setenv("CI_BASE_REF", "origin/feature-base")
  assert mutants.resolve_base_ref() == "origin/feature-base"
  assert mutants.resolve_base_ref("HEAD~2") == "HEAD~2"

  for bad in ("", "--evil", "main;rm", "a b"):
    with pytest.raises(ValueError, match="Invalid base Git ref"):
      mutants.resolve_base_ref(bad)


def test_cli_skips_empty_rust_diff_and_reports_usage_or_missing_binary(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  err = io.StringIO()
  assert mutants.run_cli(["--unknown"], repo_root=tmp_path, err_stream=err) == 2
  assert "Usage:" in err.getvalue()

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
      msg = "missing cargo-mutants"
      raise FileNotFoundError(msg)
    return "/usr/bin/cargo"

  monkeypatch.setattr(mutants, "collect_rust_diff", fake_non_empty_diff)
  monkeypatch.setattr(git_cli, "resolve_executable", fake_missing_exe)
  missing_err = io.StringIO()
  assert mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, err_stream=missing_err) == 1
  assert "Install cargo-mutants locally" in missing_err.getvalue()
  assert "@27.1.0" not in missing_err.getvalue()

  def fake_missing_cargo(name: str, **_kwargs: object) -> str:
    msg = f"Required executable '{name}' was not found in absolute PATH directories"
    raise FileNotFoundError(msg)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_missing_cargo)
  missing_cargo_err = io.StringIO()
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, err_stream=missing_cargo_err)
    == 1
  )
  assert "Install cargo-mutants locally" not in missing_cargo_err.getvalue()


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

  captured_cmds: list[list[str]] = []
  captured_diffs: list[str] = []
  next_exit = 0

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(cmd: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    captured_cmds.append(cmd)
    diff_file = Path(cmd[cmd.index("--in-diff") + 1])
    raw_bytes = diff_file.read_bytes()
    assert b"\r\n" not in raw_bytes
    captured_diffs.append(raw_bytes.decode("utf-8"))
    return subprocess.CompletedProcess(cmd, next_exit)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)

  assert mutants.run_cargo_mutants(tmp_path, diff_text, err_stream=io.StringIO()) == 0
  assert captured_cmds[0][:3] == ["/opt/bin/cargo", "mutants", "--in-diff"]
  assert captured_diffs == [diff_text]

  next_exit = 2
  fail_err = io.StringIO()
  assert mutants.run_cargo_mutants(tmp_path, diff_text, err_stream=fail_err) == 1
  assert "exited with code 2" in fail_err.getvalue()
