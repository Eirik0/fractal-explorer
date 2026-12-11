"""Verify AGENTS.md LF line endings and byte-size budget."""

import sys
from collections.abc import Sequence
from pathlib import Path
from typing import TextIO


REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_AGENTS_MD_PATH = REPO_ROOT / "AGENTS.md"
AGENTS_MD_BYTE_BUDGET = 15_000
USAGE = "Usage: python -m tools.ci.agents_md [--path <file>]"
_PATH_FLAG_ARGS = 2


def check_agents_md(path: Path = DEFAULT_AGENTS_MD_PATH) -> str | None:
  """Return an error message if AGENTS.md violates LF or byte-budget invariants, else None."""
  if not path.is_file():
    return f"{path} does not exist"
  raw = path.read_bytes()
  if b"\r" in raw:
    return "AGENTS.md contains CRLF line endings; must use LF"
  if len(raw) >= AGENTS_MD_BYTE_BUDGET:
    return f"AGENTS.md is {len(raw)} bytes (must be < {AGENTS_MD_BYTE_BUDGET})"
  return None


def _parse_target_path(argv: Sequence[str]) -> Path | None:
  if not argv:
    return DEFAULT_AGENTS_MD_PATH
  if len(argv) == _PATH_FLAG_ARGS and argv[0] == "--path" and argv[1]:
    return Path(argv[1])
  return None


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Execute CLI check and return 0 on success, 1 on invariant failure, or 2 on usage error."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  raw_args = sys.argv[1:] if argv is None else argv
  target_path = _parse_target_path(raw_args)
  if target_path is None:
    stderr.write(f"{USAGE}\n")
    return 2
  error = check_agents_md(target_path)
  if error is not None:
    stderr.write(f"{error}\n")
    return 1
  size = target_path.stat().st_size
  stdout.write(f"AGENTS.md ok ({size} / {AGENTS_MD_BYTE_BUDGET} bytes, LF).\n")
  return 0


def main() -> None:
  """CLI entrypoint for checking AGENTS.md formatting and byte budget."""
  sys.exit(run_cli())


if __name__ == "__main__":
  main()
