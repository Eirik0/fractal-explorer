"""Cross-OS diff-scoped Tier-3 Rust mutation audit runner (`just check-mutants`)."""

import argparse
import os
import subprocess
import sys
import tempfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import TextIO, cast

from tools.ci import config, decoders, git_cli


DEFAULT_BASE_REF = "origin/main"
MUTANTS_TIMEOUT_SECONDS = 1800.0
VERSION_CHECK_TIMEOUT_SECONDS = 15.0
MAX_ADAPTIVE_JOBS = 8
ADAPTIVE_CPU_DIVISOR = 4
JOBS_ENV_VAR = "CARGO_MUTANTS_JOBS"
USAGE = "Usage: python -m tools.tasks.mutants [--base <git-ref>] [--jobs <count>]"


class _MutantsArgs(argparse.Namespace):
  base: str | None = None
  jobs: str | None = None


def main() -> None:
  """CLI entrypoint executed by local and Linux CI `check-mutants` audits."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path | None = None,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Run diff-scoped cargo-mutants audit; return 0 on pass/empty diff, 1 on failure, 2 on usage."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  parsed = _parse_args(sys.argv[1:] if argv is None else argv, stderr)
  if parsed is None:
    return 2

  try:
    base_ref = resolve_base_ref(parsed.base)
    jobs = resolve_jobs(parsed.jobs)
    diff_text = collect_rust_diff(resolved_root, base_ref)
    if not diff_text.strip():
      stdout.write(
        f"check-mutants: no workspace Rust diff against '{base_ref}'; skipping mutation audit.\n"
      )
      return 0
    return run_cargo_mutants(resolved_root, diff_text, jobs=jobs, error_stream=stderr)
  except FileNotFoundError as error:
    stderr.write(f"check-mutants error: {error}\n")
    if "cargo-mutants" in str(error):
      pinned = read_pinned_mutants_version(resolved_root)
      install_command = (
        f"cargo install --locked cargo-mutants --version {pinned}"
        if pinned is not None
        else "cargo install --locked cargo-mutants"
      )
      stderr.write(
        f"Install cargo-mutants locally (`{install_command}`) to run `just check-mutants`.\n"
      )
    return 1
  except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
    stderr.write(f"check-mutants error: {error}\n")
    return 1


def resolve_base_ref(
  base_override: str | None = None,
  *,
  env: Mapping[str, str] | None = None,
) -> str:
  """Resolve and validate the Git base ref (CLI override > GITHUB_BASE_REF > origin/main)."""
  if base_override is not None:
    candidate = base_override.strip()
  else:
    source_env = os.environ if env is None else env
    gh_base = source_env.get("GITHUB_BASE_REF", "").strip()
    candidate = f"origin/{gh_base}" if gh_base else DEFAULT_BASE_REF
  if not candidate or candidate.startswith("-") or not _is_safe_ref(candidate):
    message = f"Invalid base Git ref '{candidate}'"
    raise ValueError(message)
  return candidate


def collect_rust_diff(repo_root: Path, base_ref: str) -> str:
  """Return unified Git diff of workspace Rust files from merge-base(base_ref, HEAD) to worktree."""
  merge_base = git_cli.git_check_output(
    repo_root, "merge-base", "--end-of-options", base_ref, "HEAD"
  ).strip()
  target_ref = merge_base or base_ref
  path_specs = _workspace_rust_path_specs(repo_root)
  return git_cli.git_check_output(
    repo_root,
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--end-of-options",
    target_ref,
    "--",
    *path_specs,
  )


def run_cargo_mutants(
  repo_root: Path,
  diff_text: str,
  *,
  jobs: int | None = None,
  error_stream: TextIO | None = None,
  timeout: float = MUTANTS_TIMEOUT_SECONDS,
) -> int:
  """Invoke cargo-mutants --in-diff with adaptive parallelism and map exit status to 0 or 1."""
  stderr = sys.stderr if error_stream is None else error_stream
  resolved_jobs = resolve_jobs() if jobs is None else _parse_positive_jobs(jobs, "jobs")
  cargo_exe = git_cli.resolve_executable("cargo")
  _ = git_cli.resolve_executable("cargo-mutants")
  _verify_mutants_version(cargo_exe, repo_root)
  _ensure_output_dir(repo_root)

  with tempfile.TemporaryDirectory(prefix="repo_mutants_") as temp_dir:
    diff_path = Path(temp_dir) / "branch.diff"
    diff_path.write_text(diff_text, encoding="utf-8", newline="\n")
    process = subprocess.run(
      [
        cargo_exe,
        "mutants",
        "--in-diff",
        str(diff_path),
        "-j",
        str(resolved_jobs),
        "--jobserver=true",
      ],
      cwd=repo_root,
      check=False,
      timeout=timeout,
    )
  if process.returncode != 0:
    stderr.write(f"check-mutants: cargo-mutants exited with code {process.returncode}.\n")
    return 1
  return 0


def resolve_jobs(
  jobs_override: str | int | None = None,
  *,
  env: Mapping[str, str] | None = None,
  cpu_count: int | None = None,
) -> int:
  """Resolve cargo-mutants parallelism (`--jobs` > `CARGO_MUTANTS_JOBS` > adaptive CPU bound)."""
  if jobs_override is not None:
    return _parse_positive_jobs(jobs_override, "--jobs")
  source_env = os.environ if env is None else env
  raw_env = source_env.get(JOBS_ENV_VAR, "").strip()
  if raw_env:
    return _parse_positive_jobs(raw_env, JOBS_ENV_VAR)
  detected_cpus = os.cpu_count() if cpu_count is None else cpu_count
  effective_cpus = max(1, detected_cpus or 1)
  return min(MAX_ADAPTIVE_JOBS, max(1, effective_cpus // ADAPTIVE_CPU_DIVISOR))


def read_pinned_mutants_version(repo_root: Path) -> str | None:
  """Read the exact pinned cargo-mutants version from .github/ci.toml if configured."""
  ci_toml = repo_root / ".github" / "ci.toml"
  if not ci_toml.is_file():
    return None
  current: object = decoders.load_toml_object(ci_toml.read_text(encoding="utf-8"))
  for key in ("toolchains", "cargo-mutants", "with", "tool"):
    if not isinstance(current, Mapping):
      return None
    current = cast("Mapping[str, object]", current).get(key)
  if isinstance(current, str) and "@" in current:
    version = current.split("@", 1)[1].strip()
    return version or None
  return None


def _ensure_output_dir(repo_root: Path) -> None:
  mutants_toml = repo_root / ".cargo" / "mutants.toml"
  if not mutants_toml.is_file():
    return
  document = decoders.load_toml_object(mutants_toml.read_text(encoding="utf-8"))
  raw_output = document.get("output")
  if not isinstance(raw_output, str) or not raw_output.strip():
    return
  output_path = Path(raw_output.strip())
  if output_path.is_absolute() or ".." in output_path.parts:
    return
  (repo_root / output_path).mkdir(parents=True, exist_ok=True)


def _verify_mutants_version(cargo_exe: str, repo_root: Path) -> None:
  expected = read_pinned_mutants_version(repo_root)
  if expected is None:
    return
  process = subprocess.run(
    [cargo_exe, "mutants", "--version"],
    cwd=repo_root,
    check=False,
    capture_output=True,
    text=True,
    timeout=VERSION_CHECK_TIMEOUT_SECONDS,
  )
  if process.returncode != 0:
    detail = process.stderr.strip() or process.stdout.strip() or f"exit code {process.returncode}"
    message = f"Failed to query local cargo-mutants version: {detail}"
    raise RuntimeError(message)
  tokens = process.stdout.strip().split()
  actual = tokens[-1] if tokens else ""
  if actual != expected:
    message = (
      f"cargo-mutants version mismatch: local '{actual}' != pinned '{expected}' in "
      f".github/ci.toml; run `cargo install --locked cargo-mutants --version {expected}`."
    )
    raise RuntimeError(message)


def _parse_positive_jobs(raw: str | int, source: str) -> int:
  if isinstance(raw, bool):
    message = f"Invalid {source} value '{raw}': expected a positive integer"
    raise TypeError(message)
  try:
    parsed = int(raw) if isinstance(raw, int) else int(raw.strip())
  except ValueError as error:
    message = f"Invalid {source} value '{raw}': expected a positive integer"
    raise ValueError(message) from error
  if parsed < 1:
    message = f"Invalid {source} value '{raw}': expected >= 1"
    raise ValueError(message)
  return parsed


def _workspace_rust_path_specs(repo_root: Path) -> tuple[str, ...]:
  manifest = repo_root / "Cargo.toml"
  if not manifest.is_file():
    return ("*.rs",)
  document = decoders.load_toml_object(manifest.read_text(encoding="utf-8"))
  workspace = document.get("workspace")
  if not isinstance(workspace, Mapping):
    return ("*.rs",)
  raw_members = cast("Mapping[str, object]", workspace).get("members")
  if not isinstance(raw_members, Sequence) or isinstance(raw_members, (str, bytes)):
    return ("*.rs",)
  specs = tuple(
    f":(glob){str(member).strip('/')}/**/*.rs"
    for member in cast("Sequence[object]", raw_members)
    if str(member).strip("/")
  )
  return specs or ("*.rs",)


def _parse_args(argv: Sequence[str], stderr: TextIO) -> _MutantsArgs | None:
  parser = argparse.ArgumentParser(prog="python -m tools.tasks.mutants", add_help=False)
  parser.add_argument("--base", default=None)
  parser.add_argument("--jobs", default=None)
  try:
    return parser.parse_args(argv, namespace=_MutantsArgs())
  except SystemExit:
    stderr.write(f"{USAGE}\n")
    return None


def _is_safe_ref(value: str) -> bool:
  return bool(value) and all(
    char.isascii() and (char.isalnum() or char in "_./-~^") for char in value
  )


if __name__ == "__main__":
  main()
