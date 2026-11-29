"""Tests for pre-review static AGENTS.md LF and byte-budget invariant checks."""

import tempfile
import unittest
from pathlib import Path

from review_loop.static_checks import RULE_HARD_LIMIT_BYTES, RULE_SOFT_LIMIT_BYTES, check_static_invariants


class TestStaticChecks(unittest.TestCase):
  def test_detects_crlf_and_byte_budget_thresholds_on_agents_md(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      self.assertEqual(check_static_invariants(repo_root=repo), [])

      (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
      self.assertEqual(check_static_invariants(repo_root=repo), [])

      (repo / "AGENTS.md").write_bytes(b"line1\r\nline2\r\n")
      crlf_issues = check_static_invariants(repo_root=repo)
      self.assertEqual(len(crlf_issues), 1)
      self.assertIn("CRLF", crlf_issues[0]["title"])

      (repo / "AGENTS.md").write_bytes(b"a" * RULE_SOFT_LIMIT_BYTES)
      soft_issues = check_static_invariants(repo_root=repo)
      self.assertEqual(soft_issues[0]["severity"], "medium")

      (repo / "AGENTS.md").write_bytes(b"a" * RULE_HARD_LIMIT_BYTES)
      hard_issues = check_static_invariants(repo_root=repo)
      self.assertEqual(hard_issues[0]["severity"], "high")
