"""Cross-platform build-artifact and .venv-safe dependency cleanup helper."""

import contextlib
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import uuid
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import TextIO, cast

from tools.ci import config
from tools.ci.decoders import load_json_object


SKIP_TSBUILDINFO_DIRS = frozenset({".cache", ".git", ".venv", "node_modules", "target"})
CLEAN_ALL_STATIC_PATHS = (
  ".cache",
  ".cargo-tools",
  ".hypothesis",
  ".pytest_cache",
  ".ruff_cache",
  ".rumdl_cache",
  ".venv",
  "node_modules",
  "tools/tarski/target",
)
USAGE = "Usage: python -m tools.tasks.clean <build | all> [--repo-root <path>]"
VENV_STUB_PREFIX = "venv-clean-stub-"
CLEAN_REEXEC_TIMEOUT_SECONDS = 120.0
_REPO_ROOT_ARG_TOKENS = 2


def main() -> None:
  """CLI entrypoint for python -m tools.tasks.clean."""
  sys.exit(run_cli())


def run_cli(argv: Sequence[str] | None = None, *, error_stream: TextIO | None = None) -> int:
  """Execute CLI cleanup command and return 0 on success, 1 on OS failure, or 2 on usage error."""
  stderr = sys.stderr if error_stream is None else error_stream
  raw_args = list(sys.argv[1:] if argv is None else argv)
  parsed = _parse_args(raw_args)
  if parsed is None:
    stderr.write(f"{USAGE}\n")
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
  except OSError as exc:
    stderr.write(f"clean ({mode}) failed: {exc}\n")
    return 1
  return 0


def clean_all_artifacts(repo_root: Path | None = None) -> list[Path]:
  """Remove incremental build artifacts, tool caches, and local dependency directories."""
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  removed = clean_build_artifacts(resolved_root)
  relative_paths = (*_discover_workspace_node_modules(resolved_root), *CLEAN_ALL_STATIC_PATHS)
  for relative_path in relative_paths:
    target = resolved_root / relative_path
    if target.exists() or target.is_symlink():
      _remove_path(target)
      removed.append(target)
  return removed


def clean_build_artifacts(repo_root: Path | None = None) -> list[Path]:
  """Remove incremental *.tsbuildinfo files while preserving tools/tarski/target."""
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  removed: list[Path] = []
  for current_root, dirnames, filenames in os.walk(resolved_root):
    dirnames[:] = sorted(name for name in dirnames if name not in SKIP_TSBUILDINFO_DIRS)
    for filename in sorted(filenames):
      if filename.endswith(".tsbuildinfo"):
        candidate = Path(current_root) / filename
        _remove_path(candidate)
        removed.append(candidate)
  return removed


def _discover_workspace_node_modules(repo_root: Path) -> tuple[str, ...]:
  package_path = repo_root / "package.json"
  if not package_path.is_file():
    return ()
  package_data = load_json_object(package_path.read_text(encoding="utf-8"))
  raw_workspaces = package_data.get("workspaces")
  if not isinstance(raw_workspaces, Sequence) or isinstance(raw_workspaces, (str, bytes)):
    return ()
  entries: list[str] = []
  for item in cast("Sequence[object]", raw_workspaces):
    if isinstance(item, str):
      cleaned = item.strip().strip("/")
      if cleaned and ".." not in cleaned.split("/"):
        entries.append(f"{cleaned}/node_modules")
  return tuple(sorted(set(entries)))


def _parse_args(argv: Sequence[str]) -> tuple[str, Path] | None:
  if not argv:
    return None
  mode = argv[0]
  if mode not in {"build", "all"}:
    return None
  rest = argv[1:]
  if not rest:
    return mode, config.REPO_ROOT
  if len(rest) == _REPO_ROOT_ARG_TOKENS and rest[0] == "--repo-root" and rest[1]:
    return mode, Path(rest[1]).resolve()
  return None


def _reexec_outside_active_windows_venv(repo_root: Path, raw_args: list[str]) -> int | None:
  if os.name != "nt":
    return None
  venv_dir = (repo_root / ".venv").resolve()
  if Path(sys.prefix).resolve() != venv_dir:
    return None
  base_exe = Path(getattr(sys, "_base_executable", sys.executable)).resolve()
  current_exe = Path(sys.executable)
  if current_exe.exists() and current_exe.resolve().is_relative_to(venv_dir):
    park_dir = _select_same_volume_park_dir(current_exe, repo_root, venv_dir)
    _sweep_stale_venv_stubs(park_dir)
    parked = park_dir / f"{VENV_STUB_PREFIX}{uuid.uuid4().hex}-{current_exe.name}"
    current_exe.replace(parked)
  child_args = (
    list(raw_args) if "--repo-root" in raw_args else [*raw_args, "--repo-root", str(repo_root)]
  )
  env = dict(os.environ)
  source_root = Path(__file__).resolve().parents[2]
  existing_py_path = env.get("PYTHONPATH", "")
  env["PYTHONPATH"] = (
    f"{source_root}{os.pathsep}{existing_py_path}" if existing_py_path else str(source_root)
  )
  result = subprocess.run(
    [str(base_exe), "-S", "-m", "tools.tasks.clean", *child_args],
    cwd=source_root,
    env=env,
    check=False,
    timeout=CLEAN_REEXEC_TIMEOUT_SECONDS,
  )
  return result.returncode


def _select_same_volume_park_dir(current_exe: Path, repo_root: Path, venv_dir: Path) -> Path:
  temp_dir = Path(tempfile.gettempdir())
  if temp_dir.drive.lower() == current_exe.drive.lower():
    return temp_dir
  dot_git = repo_root / ".git"
  if dot_git.is_dir():
    return dot_git
  return venv_dir.parent


def _sweep_stale_venv_stubs(park_dir: Path) -> None:
  for stale in park_dir.glob(f"{VENV_STUB_PREFIX}*"):
    with contextlib.suppress(OSError):
      if stale.is_file() and not stale.is_symlink():
        stale.unlink()


def _remove_path(target: Path) -> None:
  if target.is_symlink():
    target.unlink()
    return
  if target.is_file():
    try:
      target.unlink()
    except PermissionError:
      target.chmod(stat.S_IWRITE)
      target.unlink()
    return
  if target.is_dir():
    shutil.rmtree(target, onexc=_handle_remove_readonly)


def _handle_remove_readonly(
  function: Callable[[str], object], path_str: str, exc: BaseException
) -> None:
  if isinstance(exc, PermissionError):
    path = Path(path_str)
    if not path.is_symlink() and path.exists() and not path.is_dir():
      path.chmod(stat.S_IWRITE)
      function(path_str)
      return
  raise exc


if __name__ == "__main__":
  main()
