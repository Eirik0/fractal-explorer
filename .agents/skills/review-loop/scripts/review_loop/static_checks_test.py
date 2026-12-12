"""Tests for pre-review protected-branch and AGENTS.md invariant checks."""

from pathlib import Path

from review_loop.git_test_support import init_git_repo, run_git_cmd
from review_loop.static_checks import (
  RULE_HARD_LIMIT_BYTES,
  RULE_SOFT_LIMIT_BYTES,
  check_static_invariants,
)


def test_detects_crlf_and_byte_budget_thresholds_on_agents_md(tmp_path: Path) -> None:
  assert check_static_invariants(repo_root=tmp_path) == []

  (tmp_path / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  assert check_static_invariants(repo_root=tmp_path) == []

  (tmp_path / "AGENTS.md").write_bytes(b"line1\r\nline2\r\n")
  crlf_issues = check_static_invariants(repo_root=tmp_path)
  assert len(crlf_issues) == 1
  assert "CRLF" in crlf_issues[0]["title"]

  (tmp_path / "AGENTS.md").write_bytes(b"a" * RULE_SOFT_LIMIT_BYTES)
  assert check_static_invariants(repo_root=tmp_path)[0]["severity"] == "medium"

  (tmp_path / "AGENTS.md").write_bytes(b"a" * RULE_HARD_LIMIT_BYTES)
  assert check_static_invariants(repo_root=tmp_path)[0]["severity"] == "high"

  (tmp_path / "repo_lint.toml").write_text(
    "[general]\nagents_md_soft_max_bytes = 20\nagents_md_hard_max_bytes = 40\n",
    encoding="utf-8",
  )
  (tmp_path / "AGENTS.md").write_bytes(b"a" * 25)
  assert check_static_invariants(repo_root=tmp_path)[0]["severity"] == "medium"


def test_rejects_protected_main_branch_until_feature_branch_created(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")

  on_main = check_static_invariants(repo_root=repo)
  assert len(on_main) == 1
  assert on_main[0]["severity"] == "high"
  assert on_main[0]["file"] == ".git/HEAD"
  assert check_static_invariants(repo_root=repo, check_branch=False) == []

  run_git_cmd(repo, "switch", "-c", "add-widget")
  assert check_static_invariants(repo_root=repo) == []
