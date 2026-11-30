"""Deterministic pre-review static checks for protected branches and AGENTS.md budgets."""

import subprocess
from pathlib import Path

from review_loop.git_diff import DEFAULT_REPO_ROOT


RULE_SOFT_LIMIT_BYTES = 15_000
RULE_HARD_LIMIT_BYTES = 22_000
PROTECTED_BRANCH = "main"


def _check_protected_branch(repo_root: Path) -> dict[str, str] | None:
  if not (repo_root / ".git").exists():
    return None
  result = subprocess.run(  # noqa: S603
    ["git", "-C", str(repo_root), "symbolic-ref", "--quiet", "--short", "HEAD"],  # noqa: S607
    check=False,
    capture_output=True,
    text=True,
  )
  branch = result.stdout.strip()
  if result.returncode != 0 or branch != PROTECTED_BRANCH:
    return None
  return {
    "severity": "high",
    "file": ".git/HEAD",
    "title": f"Active branch is protected branch '{branch}'",
    "recommendation": "Sync 'main' with 'origin/main' (--ff-only) and switch to a feature branch before reviewing.",
  }


def check_static_invariants(
  repo_root: Path = DEFAULT_REPO_ROOT,
  *,
  check_branch: bool = True,
) -> list[dict[str, str]]:
  """Check active git branch, AGENTS.md LF line endings, and byte budgets before launching reviewers."""
  issues: list[dict[str, str]] = []
  if check_branch:
    branch_issue = _check_protected_branch(repo_root)
    if branch_issue is not None:
      issues.append(branch_issue)

  agents_path = repo_root / "AGENTS.md"
  if not agents_path.is_file():
    return issues

  raw = agents_path.read_bytes()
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
