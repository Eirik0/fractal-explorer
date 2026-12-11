"""Isolated temporary Git repository helpers for review_loop tests."""

import contextlib
import os
import subprocess
import tempfile
from collections.abc import Generator
from pathlib import Path
from unittest.mock import patch


def run_git_cmd(repo: Path, *args: str) -> None:
  """Run a git subcommand inside repo."""
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)  # noqa: S603, S607


def git_commit_all(repo: Path, message: str) -> None:
  """Stage all files in repo and create an unsigned commit."""
  run_git_cmd(repo, "add", "-A")
  run_git_cmd(repo, "commit", "--no-gpg-sign", "-m", message)


@contextlib.contextmanager
def temp_git_repo() -> Generator[Path]:
  """Yield a temporary Git repository on branch main isolated from host Git config and env."""
  clean_env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
  clean_env["GIT_CONFIG_NOSYSTEM"] = "1"
  clean_env["GIT_CONFIG_GLOBAL"] = os.devnull
  with patch.dict(os.environ, clean_env, clear=True), tempfile.TemporaryDirectory() as tmp:
    repo = Path(tmp)
    subprocess.run(["git", "init", "-b", "main", str(repo)], check=True, capture_output=True)  # noqa: S603, S607
    run_git_cmd(repo, "config", "user.email", "test@example.com")
    run_git_cmd(repo, "config", "user.name", "Test")
    yield repo
