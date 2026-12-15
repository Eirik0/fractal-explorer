"""Deterministic pre-review static checks unified with repo_lint.toml AGENTS.md budgets."""

from pathlib import Path

from review_loop.git_diff import DEFAULT_REPO_ROOT, read_symbolic_branch_name
from tools.py_repo_lint.check import (
  DEFAULT_AGENTS_MD_HARD_MAX_BYTES,
  DEFAULT_AGENTS_MD_PATH,
  DEFAULT_AGENTS_MD_SOFT_MAX_BYTES,
  load_py_lint_config,
)


RULE_SOFT_LIMIT_BYTES = DEFAULT_AGENTS_MD_SOFT_MAX_BYTES
RULE_HARD_LIMIT_BYTES = DEFAULT_AGENTS_MD_HARD_MAX_BYTES
PROTECTED_BRANCH = "main"


def check_static_invariants(
  repo_root: Path = DEFAULT_REPO_ROOT,
  *,
  check_branch: bool = True,
) -> list[dict[str, str]]:
  """Check active git branch, AGENTS.md LF line endings, and repo_lint.toml byte budgets."""
  issues: list[dict[str, str]] = []
  if check_branch:
    branch_issue = _check_protected_branch(repo_root)
    if branch_issue is not None:
      issues.append(branch_issue)

  agents_rel, soft_limit, hard_limit = _load_agents_md_budget(repo_root)
  agents_path = repo_root / agents_rel
  if not agents_path.is_file():
    return issues

  raw = agents_path.read_bytes()
  if b"\r" in raw:
    issues.append(
      {
        "severity": "high",
        "file": agents_rel,
        "title": f"{agents_rel} contains CRLF (\\r) line endings",
        "recommendation": (
          f"Convert {agents_rel} strictly to LF line endings so Windows and Linux byte "
          "counts match."
        ),
      }
    )

  size = len(raw)
  if size >= hard_limit:
    issues.append(
      {
        "severity": "high",
        "file": agents_rel,
        "title": f"{agents_rel} is {size} bytes (>= {hard_limit}-byte hard cap)",
        "recommendation": (
          f"Compress {agents_rel} below {soft_limit} bytes to avoid Antigravity rule truncation."
        ),
      }
    )
  elif size >= soft_limit:
    issues.append(
      {
        "severity": "medium",
        "file": agents_rel,
        "title": f"{agents_rel} is {size} bytes (>= {soft_limit}-byte soft budget)",
        "recommendation": (
          f"Move procedural playbooks into .agents/skills/ or docs/style/ to keep {agents_rel} < "
          f"{soft_limit} bytes."
        ),
      }
    )
  return issues


def _check_protected_branch(repo_root: Path) -> dict[str, str] | None:
  if not (repo_root / ".git").exists():
    return None
  branch = read_symbolic_branch_name(repo_root)
  if branch != PROTECTED_BRANCH:
    return None
  return {
    "severity": "high",
    "file": ".git/HEAD",
    "title": f"Active branch is protected branch '{branch}'",
    "recommendation": (
      "Sync 'main' with 'origin/main' (--ff-only) and switch to a feature branch before reviewing."
    ),
  }


def _load_agents_md_budget(repo_root: Path) -> tuple[str, int, int]:
  if not (repo_root / "repo_lint.toml").is_file():
    return DEFAULT_AGENTS_MD_PATH, RULE_SOFT_LIMIT_BYTES, RULE_HARD_LIMIT_BYTES
  cfg = load_py_lint_config(repo_root)
  return cfg.agents_md_path, cfg.agents_md_soft_max_bytes, cfg.agents_md_hard_max_bytes
