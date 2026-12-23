"""CWD-safe PATH executable lookup and Git subprocess boundary for tools.ci."""

import os
import shutil
import subprocess
from collections.abc import Mapping
from pathlib import Path


GIT_COMMAND_TIMEOUT_SECONDS = 30.0
GIT_REPO_ENV_VARS = frozenset(
  {
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_WORK_TREE",
  }
)


def git_check_output(
  repo_root: Path,
  *args: str,
  strip_repo_env: bool = True,
  timeout: float = GIT_COMMAND_TIMEOUT_SECONDS,
) -> str:
  """Execute a checked read-only git command rooted at repo_root and return UTF-8 stdout."""
  result = run_git(repo_root, *args, strip_repo_env=strip_repo_env, timeout=timeout)
  if result.returncode != 0:
    detail = result.stderr.strip()
    suffix = f": {detail}" if detail else ""
    message = f"git {' '.join(args)} failed with exit code {result.returncode}{suffix}"
    raise RuntimeError(message)
  return result.stdout


def run_git(
  repo_root: Path,
  *args: str,
  strip_repo_env: bool = True,
  timeout: float = GIT_COMMAND_TIMEOUT_SECONDS,
) -> subprocess.CompletedProcess[str]:
  """Run a git subcommand at repo_root using a leaf-symlink-preserving absolute PATH binary."""
  git_exe = resolve_executable("git")
  run_env = (
    {
      key: value
      for key, value in os.environ.items()
      if key not in GIT_REPO_ENV_VARS and not (os.name == "nt" and value == "")
    }
    if (strip_repo_env and (os.environ.keys() & GIT_REPO_ENV_VARS))
    else None
  )
  return subprocess.run(
    [git_exe, "-C", str(repo_root), "-c", "core.quotePath=false", *args],
    env=run_env,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=timeout,
  )


def resolve_executable(name: str, *, env: Mapping[str, str] | None = None) -> str:
  """Resolve a bare executable basename from absolute PATH entries without dereferencing shims."""
  if not name or name in {".", ".."} or Path(name).name != name:
    message = f"Executable lookup requires a bare basename, got '{name}'"
    raise ValueError(message)
  cwd = _try_resolve_path(Path.cwd())
  source_env = os.environ if env is None else env
  raw_path = source_env.get("PATH", "")
  for entry in raw_path.split(os.pathsep):
    cleaned = entry.strip('"') if os.name == "nt" else entry
    if not cleaned:
      continue
    dir_path = Path(cleaned)
    if not dir_path.is_absolute():
      continue
    resolved_dir = _try_resolve_path(dir_path)
    if resolved_dir is None or (cwd is not None and resolved_dir == cwd):
      continue
    found = shutil.which(str(dir_path / name))
    if found is not None:
      return found
  message = f"Required executable '{name}' was not found in absolute PATH directories"
  raise FileNotFoundError(message)


def _try_resolve_path(path: Path) -> Path | None:
  try:
    return path.resolve()
  except OSError, RuntimeError:
    return None
