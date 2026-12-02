"""Tests for end-to-end async run_review orchestration and Round 2 lens targeting."""

import asyncio
import io
import json
import unittest
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from unittest.mock import patch

from review_loop import run_review
from review_loop.rubric import LensSpec
from tests.git_helpers import git_commit_all, run_git_cmd, temp_git_repo


def _run_mock_review(
  repo: Path,
  args: Mapping[str, object],
) -> tuple[dict[str, object], list[str]]:
  spawned_prompts: list[str] = []

  async def fake_agent(prompt: str, **_kwargs: object) -> Mapping[str, object]:
    spawned_prompts.append(prompt)
    return {"findings": []}

  async def fake_parallel(
    items: Sequence[LensSpec],
    fn: Callable[[LensSpec], Awaitable[Mapping[str, object]]],
  ) -> list[Mapping[str, object]]:
    return [await fn(item) for item in items]

  def fake_log(*_parts: object) -> None:
    return

  def fake_phase(_name: str) -> None:
    return

  runtime: dict[str, object] = {
    "args": args,
    "log": fake_log,
    "phase": fake_phase,
    "agent": fake_agent,
    "parallel": fake_parallel,
  }
  stdout = io.StringIO()
  with patch("sys.stdout", stdout):
    asyncio.run(run_review(runtime, repo_root=repo))
  return json.loads(stdout.getvalue()), spawned_prompts


class TestWorkflow(unittest.TestCase):
  def test_run_review_routes_specialists_handles_branch_chains_and_skips_lockfile_only_diffs(self) -> None:
    with temp_git_repo() as repo:
      (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
      (repo / "Cargo.lock").write_text("v1\n", encoding="utf-8")
      git_commit_all(repo, "init")

      run_git_cmd(repo, "switch", "-c", "update-ci-and-ui")
      (repo / "Cargo.lock").write_text("v2\n", encoding="utf-8")
      lock_report, lock_prompts = _run_mock_review(repo, {"base": "HEAD", "user_goal": "Lockfile update"})
      self.assertEqual(lock_report["status"], "clean")
      self.assertEqual(lock_report["active_lenses"], [])
      self.assertEqual(lock_report["touched_files"], ["Cargo.lock"])
      self.assertEqual(lock_prompts, [])

      (repo / "Makefile").write_text("check:\n\t@echo ok\n", encoding="utf-8")
      git_commit_all(repo, "Update Makefile")
      single_report, single_prompts = _run_mock_review(repo, {"base": "main...", "user_goal": "Single commit check"})
      self.assertEqual(
        single_report["active_lenses"],
        ["simplification-architecture", "idioms-tests-docs", "ci-build-tooling"],
      )
      self.assertNotIn("## Branch Commit Chain", single_prompts[0])

      ui_dir = repo / "fractal-explorer-ui" / "src"
      ui_dir.mkdir(parents=True)
      (ui_dir / "style.css").write_text("body { margin: 0; }\n", encoding="utf-8")
      git_commit_all(repo, "Add UI style")
      report, branch_prompts = _run_mock_review(
        repo,
        {
          "base": "main...",
          "user_goal": "CI and UI update",
          "approved_decisions": ["Use CSS custom properties", "Keep Makefile target names"],
          "focus_files": ["fractal-explorer-ui/src/style.css"],
        },
      )
      self.assertEqual(report["status"], "clean")
      self.assertEqual(
        report["active_lenses"],
        ["simplification-architecture", "idioms-tests-docs", "ui-layout-css-a11y", "ci-build-tooling"],
      )
      self.assertEqual(len(branch_prompts), 4)
      self.assertIn("## Branch Commit Chain (2)", branch_prompts[0])
      self.assertIn("## User-Approved Architectural Decisions (Do Not Revisit)", branch_prompts[0])
      self.assertIn("- Use CSS custom properties\n- Keep Makefile target names", branch_prompts[0])
      self.assertIn("Update Makefile", branch_prompts[0])
      self.assertIn("Add UI style", branch_prompts[0])

      r2_report, r2_prompts = _run_mock_review(
        repo,
        {
          "base": "main...",
          "user_goal": "CI and UI update",
          "prior_fixes": "Adjusted CSS margin.",
          "focus_files": "fractal-explorer-ui/src/style.css, README.md",
        },
      )
      self.assertEqual(
        r2_report["active_lenses"],
        ["simplification-architecture", "idioms-tests-docs", "ui-layout-css-a11y"],
      )
      self.assertEqual(len(r2_prompts), 3)
      self.assertIn("Round 2 convergence mode", r2_prompts[0])
