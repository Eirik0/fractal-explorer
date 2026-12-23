"""Unit tests for tools.ci.git_cli CWD-safe PATH lookup and Git execution boundary."""

import os
import stat
import subprocess
from pathlib import Path

import pytest

from tools.ci import git_cli


def test_resolve_executable_ignores_cwd_preserves_leaf_symlinks_and_handles_quoted_win_path(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  cwd = tmp_path / "untrusted_cwd"
  relative_bin = cwd / "relative_bin"
  safe_bin = tmp_path / "trusted bin"
  cwd.mkdir()
  relative_bin.mkdir()
  safe_bin.mkdir()

  exe_name = "probe_tool.cmd" if os.name == "nt" else "probe_tool"
  for folder in (cwd, relative_bin, safe_bin):
    target = folder / exe_name
    target.write_text("@echo off\r\n" if os.name == "nt" else "#!/bin/sh\n", encoding="utf-8")
    target.chmod(stat.S_IRUSR | stat.S_IWUSR | stat.S_IXUSR)

  monkeypatch.chdir(cwd)
  bad_dir = tmp_path / "unready_volume"
  original_resolve = Path.resolve

  def guarded_resolve(self: Path, strict: bool = False) -> Path:
    if self == bad_dir:
      raise OSError
    return original_resolve(self, strict=strict)

  monkeypatch.setattr(Path, "resolve", guarded_resolve)
  safe_entry = f'"{safe_bin}"' if os.name == "nt" else str(safe_bin)
  crafted_path = os.pathsep.join(["", ".", str(cwd), str(bad_dir), "relative_bin", safe_entry])
  resolved = git_cli.resolve_executable("probe_tool", env={"PATH": crafted_path})
  assert Path(resolved) == safe_bin / exe_name

  with pytest.raises(ValueError, match="bare basename"):
    git_cli.resolve_executable("../probe_tool", env={"PATH": str(safe_bin)})

  with pytest.raises(FileNotFoundError, match="probe_tool"):
    git_cli.resolve_executable(
      "probe_tool", env={"PATH": os.pathsep.join(["", ".", "relative_bin"])}
    )

  shim_dir = tmp_path / "shims"
  shim_dir.mkdir()
  shim_link = shim_dir / exe_name
  try:
    shim_link.symlink_to(safe_bin / exe_name)
  except OSError:
    return
  shim_resolved = git_cli.resolve_executable("probe_tool", env={"PATH": str(shim_dir)})
  assert Path(shim_resolved) == shim_link


def test_run_git_strips_repo_env_and_git_check_output_translates_failures(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = tmp_path / "repo"
  other = tmp_path / "other_git_dir"
  repo.mkdir()
  other.mkdir()
  subprocess.run(["git", "init", "-b", "main", str(repo)], check=True, capture_output=True)
  subprocess.run(
    ["git", "init", "--bare", "-b", "other", str(other)], check=True, capture_output=True
  )

  monkeypatch.setenv("GIT_DIR", str(other))
  result = git_cli.run_git(repo, "symbolic-ref", "--short", "HEAD")
  assert result.returncode == 0
  assert result.stdout.strip() == "main"

  out = git_cli.git_check_output(repo, "symbolic-ref", "--short", "HEAD")
  assert out.strip() == "main"

  with pytest.raises(RuntimeError, match="failed with exit code"):
    git_cli.git_check_output(repo, "rev-parse", "--verify", "refs/heads/nonexistent")
