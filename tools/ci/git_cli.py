"""CWD-safe PATH executable lookup and Git subprocess boundary for tools.ci."""

import os
import shutil
import subprocess
from collections.abc import Mapping
from pathlib import Path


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
  strip_repo_env: bool = False,
) -> str:
  """Execute a checked read-only git command rooted at repo_root and return UTF-8 stdout."""
  result = run_git(repo_root, *args, strip_repo_env=strip_repo_env)
  if result.returncode != 0:
    detail = result.stderr.strip()
    suffix = f": {detail}" if detail else ""
    msg = f"git {' '.join(args)} failed with exit code {result.returncode}{suffix}"
    raise RuntimeError(msg)
  return result.stdout


def run_git(
  repo_root: Path,
  *args: str,
  strip_repo_env: bool = False,
) -> subprocess.CompletedProcess[str]:
  """Run a git subcommand at repo_root using a leaf-symlink-preserving absolute PATH binary."""
  git_exe = resolve_executable("git")
  run_env = (
    {key: val for key, val in os.environ.items() if key not in GIT_REPO_ENV_VARS}
    if strip_repo_env
    else None
  )
  return subprocess.run(
    [git_exe, "-C", str(repo_root), "-c", "core.quotePath=false", *args],
    env=run_env,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
  )


def resolve_executable(name: str, *, env: Mapping[str, str] | None = None) -> str:
  """Resolve a bare executable basename from absolute PATH entries without dereferencing shims."""
  if not name or name in {".", ".."} or Path(name).name != name:
    msg = f"Executable lookup requires a bare basename, got '{name}'"
    raise ValueError(msg)
  cwd = Path.cwd().resolve()
  source_env = os.environ if env is None else env
  raw_path = source_env.get("PATH", "")
  for entry in raw_path.split(os.pathsep):
    cleaned = entry.strip('"') if os.name == "nt" else entry
    if not cleaned:
      continue
    dir_path = Path(cleaned)
    if not dir_path.is_absolute() or dir_path.resolve() == cwd:
      continue
    found = shutil.which(str(dir_path / name))
    if found is not None:
      return found
  msg = f"Required executable '{name}' was not found in absolute PATH directories"
  raise FileNotFoundError(msg)
