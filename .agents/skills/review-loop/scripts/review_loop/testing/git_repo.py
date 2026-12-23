"""Isolated temporary Git repository fixtures for review_loop tests."""

import subprocess
from pathlib import Path


def init_git_repo(root: Path) -> Path:
  """Initialize a temporary Git repository on branch main inside root."""
  repo = root / "repo"
  repo.mkdir(parents=True, exist_ok=True)
  subprocess.run(["git", "init", "-b", "main", str(repo)], check=True, capture_output=True)
  run_git_command(repo, "config", "user.email", "test@example.com")
  run_git_command(repo, "config", "user.name", "Test")
  return repo


def git_commit_all(repo: Path, message: str) -> None:
  """Stage all files in repo and create an unsigned commit."""
  run_git_command(repo, "add", "-A")
  run_git_command(repo, "commit", "--no-gpg-sign", "-m", message)


def run_git_command(repo: Path, *args: str) -> None:
  """Run a git subcommand inside repo inheriting conftest.py host Git isolation."""
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)
