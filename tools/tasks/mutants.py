"""Cross-OS diff-scoped Tier-3 Rust mutation audit runner (`just check-mutants`)."""

import argparse
import os
import subprocess
import sys
import tempfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import TextIO, cast

from tools.ci import decoders, git_cli
from tools.ci.config import REPO_ROOT


DEFAULT_BASE_REF = "origin/main"
MUTANTS_TIMEOUT_SECONDS = 1800.0
USAGE = "Usage: python -m tools.tasks.mutants [--base <git-ref>]"


class _MutantsArgs(argparse.Namespace):
  base: str | None = None


def main() -> None:
  """CLI entrypoint executed by `just check-mutants` and selective CI workflow_dispatch audits."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path = REPO_ROOT,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Run diff-scoped cargo-mutants audit; return 0 on pass/empty diff, 1 on failure, 2 on usage."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  parsed = _parse_args(sys.argv[1:] if argv is None else argv, stderr)
  if parsed is None:
    return 2

  try:
    base_ref = resolve_base_ref(parsed.base)
    diff_text = collect_rust_diff(repo_root, base_ref)
    if not diff_text.strip():
      stdout.write(
        f"check-mutants: no workspace Rust diff against '{base_ref}'; skipping mutation audit.\n"
      )
      return 0
    return run_cargo_mutants(repo_root, diff_text, err_stream=stderr)
  except FileNotFoundError as err:
    stderr.write(f"check-mutants error: {err}\n")
    if "cargo-mutants" in str(err):
      stderr.write(
        "Install cargo-mutants locally (e.g. `cargo install --locked cargo-mutants`) "
        "or trigger the `check-mutants` CI workflow_dispatch audit.\n"
      )
    return 1
  except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as err:
    stderr.write(f"check-mutants error: {err}\n")
    return 1


def resolve_base_ref(base_override: str | None = None) -> str:
  """Resolve and validate the Git base ref for diff-scoped mutation auditing."""
  if base_override is not None:
    candidate = base_override.strip()
  else:
    ci_base = os.environ.get("CI_BASE_REF", "").strip()
    gh_base = os.environ.get("GITHUB_BASE_REF", "").strip()
    if ci_base:
      candidate = ci_base
    elif gh_base:
      candidate = f"origin/{gh_base}"
    else:
      candidate = DEFAULT_BASE_REF
  if not candidate or candidate.startswith("-") or not _is_safe_ref(candidate):
    msg = f"Invalid base Git ref '{candidate}'"
    raise ValueError(msg)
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
  err_stream: TextIO | None = None,
  timeout: float = MUTANTS_TIMEOUT_SECONDS,
) -> int:
  """Invoke cargo-mutants --in-diff over a temporary diff file and map exit status to 0 or 1."""
  stderr = sys.stderr if err_stream is None else err_stream
  cargo_exe = git_cli.resolve_executable("cargo")
  _ = git_cli.resolve_executable("cargo-mutants")

  with tempfile.TemporaryDirectory(prefix="repo_mutants_") as tmp_dir:
    diff_path = Path(tmp_dir) / "branch.diff"
    diff_path.write_text(diff_text, encoding="utf-8", newline="\n")
    proc = subprocess.run(
      [cargo_exe, "mutants", "--in-diff", str(diff_path)],
      cwd=repo_root,
      check=False,
      timeout=timeout,
    )
  if proc.returncode != 0:
    stderr.write(f"check-mutants: cargo-mutants exited with code {proc.returncode}.\n")
    return 1
  return 0


def _workspace_rust_path_specs(repo_root: Path) -> tuple[str, ...]:
  manifest = repo_root / "Cargo.toml"
  if not manifest.is_file():
    return ("*.rs",)
  doc = decoders.load_toml_object(manifest.read_text(encoding="utf-8"))
  workspace = doc.get("workspace")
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
  try:
    return parser.parse_args(argv, namespace=_MutantsArgs())
  except SystemExit:
    stderr.write(f"{USAGE}\n")
    return None


def _is_safe_ref(value: str) -> bool:
  return bool(value) and all(ch.isascii() and (ch.isalnum() or ch in "_./-~^") for ch in value)


if __name__ == "__main__":
  main()
