"""Deterministic pre-review static checks for AGENTS.md line endings and byte budgets."""

from pathlib import Path

from review_loop.git_diff import DEFAULT_REPO_ROOT


RULE_SOFT_LIMIT_BYTES = 15_000
RULE_HARD_LIMIT_BYTES = 22_000


def check_static_invariants(repo_root: Path = DEFAULT_REPO_ROOT) -> list[dict[str, str]]:
  """Check AGENTS.md LF line endings and byte budgets before launching reviewer agents."""
  agents_path = repo_root / "AGENTS.md"
  if not agents_path.is_file():
    return []

  raw = agents_path.read_bytes()
  issues: list[dict[str, str]] = []
  if b"\r" in raw:
    issues.append(
      {
        "severity": "high",
        "file": "AGENTS.md",
        "title": "AGENTS.md contains CRLF (\\r) line endings",
        "recommendation": "Convert AGENTS.md strictly to LF line endings so Windows and Linux byte counts match.",
      }
    )

  size = len(raw)
  if size >= RULE_HARD_LIMIT_BYTES:
    issues.append(
      {
        "severity": "high",
        "file": "AGENTS.md",
        "title": f"AGENTS.md is {size} bytes (>= {RULE_HARD_LIMIT_BYTES}-byte hard cap)",
        "recommendation": f"Compress AGENTS.md below {RULE_SOFT_LIMIT_BYTES} bytes to avoid Antigravity rule truncation.",
      }
    )
  elif size >= RULE_SOFT_LIMIT_BYTES:
    issues.append(
      {
        "severity": "medium",
        "file": "AGENTS.md",
        "title": f"AGENTS.md is {size} bytes (>= {RULE_SOFT_LIMIT_BYTES}-byte soft budget)",
        "recommendation": f"Move procedural playbooks into .agents/skills/ to keep AGENTS.md < {RULE_SOFT_LIMIT_BYTES} bytes.",
      }
    )
  return issues
