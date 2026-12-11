"""Cross-platform build-artifact and .venv-safe dependency cleanup helper."""

import os
import shutil
import stat
import subprocess
import sys
import tempfile
import uuid
from collections.abc import Callable
from pathlib import Path

from tools.ci.config import REPO_ROOT


SKIP_TSBUILDINFO_DIRS = frozenset({".git", ".venv", "node_modules", "target"})
CLEAN_ALL_REL_PATHS = (
  ".cargo-tools",
  ".hypothesis",
  ".pytest_cache",
  ".ruff_cache",
  ".rumdl_cache",
  ".venv",
  "fractal-explorer-ui/node_modules",
  "node_modules",
  "tools/repo-lint/target",
)
USAGE = "Usage: python -m tools.ci.clean <build | all> [--repo-root <path>]"


def _handle_remove_readonly(func: Callable[[str], object], path_str: str, exc: BaseException) -> None:
  if isinstance(exc, PermissionError):
    path = Path(path_str)
    if path.exists() and not path.is_dir():
      path.chmod(stat.S_IWRITE)
      func(path_str)
      return
  raise exc


def _remove_path(target: Path) -> None:
  if target.is_symlink() or target.is_file():
    target.chmod(stat.S_IWRITE)
    target.unlink()
  elif target.is_dir():
    shutil.rmtree(target, onexc=_handle_remove_readonly)


def clean_build_artifacts(repo_root: Path = REPO_ROOT) -> list[Path]:
  """Remove incremental *.tsbuildinfo files while preserving tools/repo-lint/target."""
  removed: list[Path] = []
  for current_root, dirnames, filenames in os.walk(repo_root):
    dirnames[:] = sorted(name for name in dirnames if name not in SKIP_TSBUILDINFO_DIRS)
    for filename in sorted(filenames):
      if filename.endswith(".tsbuildinfo"):
        candidate = Path(current_root) / filename
        _remove_path(candidate)
        removed.append(candidate)
  return removed


def _reexec_outside_active_windows_venv(repo_root: Path, raw_args: list[str]) -> int | None:
  if os.name != "nt":
    return None
  venv_dir = (repo_root / ".venv").resolve()
  if Path(sys.prefix).resolve() != venv_dir:
    return None
  base_exe = Path(getattr(sys, "_base_executable", sys.executable)).resolve()
  current_exe = Path(sys.executable)
  if current_exe.exists() and current_exe.resolve().is_relative_to(venv_dir):
    temp_dir = Path(tempfile.gettempdir())
    if temp_dir.drive.lower() == current_exe.drive.lower():
      parked = temp_dir / f"fe-venv-stub-{uuid.uuid4().hex}-{current_exe.name}"
      current_exe.replace(parked)
  env = dict(os.environ)
  existing_py_path = env.get("PYTHONPATH", "")
  env["PYTHONPATH"] = f"{repo_root}{os.pathsep}{existing_py_path}" if existing_py_path else str(repo_root)
  result = subprocess.run(  # noqa: S603
    [str(base_exe), "-S", "-m", "tools.ci.clean", *raw_args],
    cwd=repo_root,
    env=env,
    check=False,
  )
  return result.returncode


def clean_all_artifacts(repo_root: Path = REPO_ROOT) -> list[Path]:
  """Remove incremental build artifacts, tool caches, and local dependency directories."""
  removed = clean_build_artifacts(repo_root)
  for rel in CLEAN_ALL_REL_PATHS:
    target = repo_root / rel
    if target.exists() or target.is_symlink():
      _remove_path(target)
      removed.append(target)
  return removed


def _parse_args(argv: list[str]) -> tuple[str, Path] | None:
  if not argv:
    return None
  mode = argv[0]
  if mode not in {"build", "all"}:
    return None
  rest = argv[1:]
  if not rest:
    return mode, REPO_ROOT
  if len(rest) == 2 and rest[0] == "--repo-root" and rest[1]:  # noqa: PLR2004
    return mode, Path(rest[1]).resolve()
  return None


def run_cli(argv: list[str] | None = None) -> int:
  """Execute CLI cleanup command and return 0 on success, 1 on OS failure, or 2 on usage error."""
  raw_args = list(sys.argv[1:] if argv is None else argv)
  parsed = _parse_args(raw_args)
  if parsed is None:
    sys.stderr.write(f"{USAGE}\n")
    return 2
  mode, repo_root = parsed
  if mode == "all":
    reexec_code = _reexec_outside_active_windows_venv(repo_root, raw_args)
    if reexec_code is not None:
      return reexec_code
  try:
    if mode == "build":
      clean_build_artifacts(repo_root)
    else:
      clean_all_artifacts(repo_root)
  except OSError as err:
    sys.stderr.write(f"clean ({mode}) failed: {err}\n")
    return 1
  return 0


if __name__ == "__main__":
  sys.exit(run_cli())
