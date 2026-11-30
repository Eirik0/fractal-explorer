"""Verify AGENTS.md LF line endings and hard byte-size cap."""

import sys
from pathlib import Path


REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_AGENTS_MD_PATH = REPO_ROOT / "AGENTS.md"
AGENTS_MD_HARD_LIMIT_BYTES = 22_000


def check_agents_md(path: Path = DEFAULT_AGENTS_MD_PATH) -> str | None:
  """Return an error message if AGENTS.md violates LF or byte-budget invariants, else None."""
  if not path.is_file():
    return f"{path} does not exist"
  raw = path.read_bytes()
  if b"\r" in raw:
    return "AGENTS.md contains CRLF line endings; must use LF"
  if len(raw) >= AGENTS_MD_HARD_LIMIT_BYTES:
    return f"AGENTS.md is {len(raw)} bytes (must be < {AGENTS_MD_HARD_LIMIT_BYTES})"
  return None


def main() -> None:
  """CLI entrypoint for checking AGENTS.md formatting and byte budget."""
  error = check_agents_md()
  if error is not None:
    sys.exit(error)
  size = DEFAULT_AGENTS_MD_PATH.stat().st_size
  sys.stdout.write(f"AGENTS.md ok ({size} / {AGENTS_MD_HARD_LIMIT_BYTES} bytes, LF).\n")


if __name__ == "__main__":
  main()
