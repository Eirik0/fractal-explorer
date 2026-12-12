"""Deterministic pre-review static checks unified with repo_lint.toml AGENTS.md budgets."""

from collections.abc import Mapping
from pathlib import Path
from typing import cast

from review_loop.git_diff import DEFAULT_REPO_ROOT, read_symbolic_branch_name
from tools.ci.decoders import load_toml_object


RULE_SOFT_LIMIT_BYTES = 15_000
RULE_HARD_LIMIT_BYTES = 22_000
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
  cfg_path = repo_root / "repo_lint.toml"
  if not cfg_path.is_file():
    return "AGENTS.md", RULE_SOFT_LIMIT_BYTES, RULE_HARD_LIMIT_BYTES
  raw_toml = load_toml_object(cfg_path.read_text(encoding="utf-8"))
  general = raw_toml.get("general")
  if not isinstance(general, Mapping):
    return "AGENTS.md", RULE_SOFT_LIMIT_BYTES, RULE_HARD_LIMIT_BYTES
  gen_map = cast("Mapping[str, object]", general)
  rel = str(gen_map.get("agents_md_path", "AGENTS.md"))
  soft_raw = gen_map.get("agents_md_soft_max_bytes", RULE_SOFT_LIMIT_BYTES)
  hard_raw = gen_map.get("agents_md_hard_max_bytes", RULE_HARD_LIMIT_BYTES)
  soft = soft_raw if isinstance(soft_raw, int) else RULE_SOFT_LIMIT_BYTES
  hard = hard_raw if isinstance(hard_raw, int) else RULE_HARD_LIMIT_BYTES
  return rel, soft, hard
