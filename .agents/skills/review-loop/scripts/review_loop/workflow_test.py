"""Tests for end-to-end async run_review orchestration, dual-mode Macro/Arbiter stages, and Pass-2 delta checks."""

import asyncio
import io
import json
import unittest
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import cast
from unittest.mock import patch

from review_loop import run_review
from review_loop.arbiter import ARBITER_ROLE_TITLE, MACRO_LENS_ID, MACRO_ROLE_TITLE
from review_loop.git_test_support import git_commit_all, run_git_cmd, temp_git_repo
from review_loop.workflow import ReviewTask


type _ResponderFn = Callable[[str, str], Mapping[str, object]]


def _default_responder(_role: str, prompt: str) -> Mapping[str, object]:
  if MACRO_ROLE_TITLE in prompt:
    return {"challenges": []}
  return {"findings": []}


def _run_mock_review(
  repo: Path,
  args: Mapping[str, object],
  *,
  responder: _ResponderFn = _default_responder,
  trajectory_steps: Sequence[Mapping[str, object]] = (),
) -> tuple[dict[str, object], list[tuple[str, str]]]:
  spawned: list[tuple[str, str]] = []

  async def fake_agent(prompt: str, **kwargs: object) -> Mapping[str, object]:
    role = str(kwargs.get("role", ""))
    spawned.append((role, prompt))
    return responder(role, prompt)

  async def fake_parallel(
    items: Sequence[ReviewTask],
    fn: Callable[[ReviewTask], Awaitable[Mapping[str, object]]],
  ) -> list[Mapping[str, object]]:
    return [await fn(item) for item in items]

  async def fake_trajectory(**_kwargs: object) -> Sequence[Mapping[str, object]]:
    return trajectory_steps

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
    "trajectory": fake_trajectory,
  }
  stdout = io.StringIO()
  with patch("sys.stdout", stdout):
    asyncio.run(run_review(runtime, repo_root=repo))
  return json.loads(stdout.getvalue()), spawned


class TestWorkflow(unittest.TestCase):
  def test_run_review_routes_dual_mode_bypasses_clean_arbiter_and_recovers_pass2_snapshot(self) -> None:
    with temp_git_repo() as repo:
      (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
      (repo / "Cargo.lock").write_text("v1\n", encoding="utf-8")
      git_commit_all(repo, "init")

      run_git_cmd(repo, "switch", "-c", "update-ci-and-ui")
      (repo / "Cargo.lock").write_text("v2\n", encoding="utf-8")
      lock_report, lock_calls = _run_mock_review(repo, {"base": "HEAD", "user_goal": "Lockfile update"})
      self.assertEqual(lock_report["status"], "clean")
      self.assertEqual(lock_report["active_lenses"], [])
      self.assertEqual(lock_calls, [])

      (repo / "justfile").write_text("check:\n  cargo test --locked --workspace\n", encoding="utf-8")
      git_commit_all(repo, "Update justfile")
      single_report, single_calls = _run_mock_review(repo, {"base": "main...", "user_goal": "Single commit check"})
      self.assertEqual(
        single_report["active_lenses"],
        ["simplification-architecture", "idioms-tests-docs", "ci-build-tooling", MACRO_LENS_ID],
      )
      self.assertTrue(single_report["macro_active"])
      self.assertFalse(single_report["arbiter_ran"])
      self.assertNotIn("## Branch Commit Chain", single_calls[0][1])

      ui_dir = repo / "fractal-explorer-ui" / "src"
      ui_dir.mkdir(parents=True)
      (ui_dir / "style.css").write_text("body { margin: 0; }\n", encoding="utf-8")
      git_commit_all(repo, "Add UI style")
      report, branch_calls = _run_mock_review(
        repo,
        {
          "base": "main...",
          "user_goal": "CI and UI update",
          "approved_decisions": ["Use CSS custom properties", "Keep justfile recipe names"],
          "focus_files": ["fractal-explorer-ui/src/style.css"],
        },
      )
      self.assertEqual(report["status"], "clean")
      self.assertEqual(
        report["active_lenses"],
        ["simplification-architecture", "idioms-tests-docs", "ui-layout-css-a11y", "ci-build-tooling", MACRO_LENS_ID],
      )
      self.assertEqual(len(branch_calls), 5)
      self.assertFalse(report["arbiter_ran"])
      self.assertIn("## Branch Commit Chain (2)", branch_calls[0][1])

      core_dir = repo / "crates" / "fractal_core" / "src"
      core_dir.mkdir(parents=True)
      (core_dir / "cartesian_space.rs").write_text("pub fn image_size() -> u32 { 1 }\n", encoding="utf-8")
      r2_report, r2_calls = _run_mock_review(
        repo,
        {
          "base": "main...",
          "user_goal": "CI and UI update",
          "prior_fixes": "Adjusted CSS margin.",
          "focus_files": "fractal-explorer-ui/src/style.css, crates/fractal_core/src/cartesian_space.rs",
        },
        trajectory_steps=[{"output": f"Logs:\n- Base=HEAD@{{1}}\nOutput:\n{json.dumps(report)}\nFooter: done"}],
      )
      self.assertFalse(r2_report["macro_active"])
      self.assertEqual(
        r2_report["active_lenses"],
        ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math", "ui-layout-css-a11y"],
      )
      self.assertEqual(len(r2_calls), 4)
      self.assertIn("Round 2 convergence mode", r2_calls[0][1])
      self.assertIn("Pass 1 -> Pass 2 Structural & Governance Delta", r2_calls[0][1])
      self.assertIn("image_size()", r2_calls[0][1])

  def test_stage2_arbiter_executes_when_stage1_has_findings_and_suppresses_on_step_scope(self) -> None:
    with temp_git_repo() as repo:
      (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
      core_dir = repo / "crates" / "fractal_core" / "src"
      core_dir.mkdir(parents=True)
      (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
      git_commit_all(repo, "init")

      run_git_cmd(repo, "switch", "-c", "feature-step")
      (core_dir / "space.rs").write_text("pub struct Space;\npub fn transform() {}\n", encoding="utf-8")

      step_report, _ = _run_mock_review(
        repo,
        {"base": "HEAD", "model": "flash", "user_goal": "Step check"},
      )
      self.assertFalse(step_report["macro_active"])
      self.assertFalse(step_report["arbiter_ran"])
      self.assertNotIn(MACRO_LENS_ID, cast("list[str]", step_report["active_lenses"]))

      def step_decision_responder(role: str, _prompt: str) -> Mapping[str, object]:
        if "simplification-architecture" in role:
          return {
            "findings": [
              {
                "disposition": "needs_decision",
                "severity": "medium",
                "file": "crates/fractal_core/src/space.rs",
                "line_start": 1,
                "line_end": 2,
                "symbol": "transform",
                "title": "Choose transform ownership",
                "reachability": "Viewport update",
                "why": "API trade-off",
                "recommendation": "Keep transform on Space.",
              }
            ]
          }
        if role == ARBITER_ROLE_TITLE:
          return {
            "vetoed_ids": [],
            "promoted_auto_fixes": [],
            "decisions": [
              {
                "source_ids": ["D1"],
                "depends_on": [],
                "severity": "medium",
                "file": "crates/fractal_core/src/space.rs",
                "title": "Choose transform ownership",
                "question": "Where should viewport transform state live?",
                "invariant_or_reachability": "Viewport update",
                "why": "API trade-off",
                "specimen": "pub fn transform() {}",
                "tradeoffs": "Space pros: pure math; cons: extra arg. Coordinator pros: fewer args; cons: mixes state.",
                "recommendation": "(Recommended) Keep transform on Space.",
                "alternatives": ["Move transform into coordinator"],
                "promote_to": "none",
              }
            ],
            "architectural_notes": ["Preserved pure Space ownership on step pass."],
          }
        return {"findings": []}

      step_dec_report, step_dec_calls = _run_mock_review(
        repo,
        {"base": "HEAD", "model": "flash", "macro_model": "pro", "user_goal": "Step check with decision"},
        responder=step_decision_responder,
      )
      self.assertFalse(step_dec_report["macro_active"])
      self.assertTrue(step_dec_report["arbiter_ran"])
      self.assertEqual(step_dec_calls[-1][0], ARBITER_ROLE_TITLE)
      step_decs = cast("list[dict[str, object]]", step_dec_report["needs_decision"])
      self.assertEqual(step_decs[0]["question"], "Where should viewport transform state live?")

      r2_clean_report, _ = _run_mock_review(
        repo,
        {"base": "HEAD", "prior_fixes": "Resolved transform ownership.", "user_goal": "Pass 2 convergence"},
        trajectory_steps=[{"output": json.dumps(step_dec_report)}],
      )
      self.assertFalse(r2_clean_report["arbiter_ran"])
      r2_map = cast("dict[str, object]", r2_clean_report["review_map"])
      self.assertEqual(r2_map["architectural_notes"], ["Preserved pure Space ownership on step pass."])

      def conflict_responder(role: str, _prompt: str) -> Mapping[str, object]:
        if "simplification-architecture" in role:
          return {
            "findings": [
              {
                "disposition": "auto_fix",
                "severity": "medium",
                "file": "crates/fractal_core/src/space.rs",
                "line_start": 1,
                "line_end": 2,
                "symbol": "Space",
                "title": "Expose Space::image_size getter",
                "reachability": "Resize call",
                "why": "Local DRY",
                "recommendation": "Add pub fn image_size.",
              }
            ]
          }
        if role == MACRO_ROLE_TITLE:
          return {
            "challenges": [
              {
                "severity": "high",
                "scope": ["crates/fractal_core/src/space.rs"],
                "title": "Keep SafeImage as sole size authority",
                "invariant_or_phase_collision": "Violates Law 3 single state owner",
                "recommendation": "Pass size explicitly to resize",
                "alternatives": ["Store size in coordinator"],
              }
            ]
          }
        if role == ARBITER_ROLE_TITLE:
          return {
            "vetoed_ids": ["A1"],
            "promoted_auto_fixes": [],
            "decisions": [
              {
                "source_ids": ["M1"],
                "depends_on": [],
                "severity": "high",
                "file": "crates/fractal_core/src/space.rs",
                "title": "Preserve SafeImage size authority",
                "question": "How should resize pass framebuffer dimensions without exposing Space::image_size?",
                "invariant_or_reachability": "Law 3 single state owner",
                "why": "Avoids coupling Space to framebuffer dimensions.",
                "specimen": "pub fn resize(&mut self, size: Size<NonZeroU32>)",
                "tradeoffs": "Explicit size arg (+4 LoC): preserves single owner; downside: extra call-site parameter.",
                "recommendation": "Pass size explicitly into resize.",
                "alternatives": ["Track target size in coordinator"],
                "promote_to": "struct_or_skill_invariant",
              }
            ],
            "architectural_notes": ["Vetoed local DRY getter leak on Space."],
          }
        return {"findings": []}

      holistic_report, calls = _run_mock_review(
        repo,
        {"base": "HEAD", "model": "inherit", "user_goal": "Holistic single-commit check"},
        responder=conflict_responder,
      )
      self.assertTrue(holistic_report["macro_active"])
      self.assertTrue(holistic_report["arbiter_ran"])
      self.assertEqual(holistic_report["vetoed_count"], 1)
      self.assertEqual(holistic_report["auto_fix"], [])
      self.assertEqual(len(cast("list[object]", holistic_report["needs_decision"])), 1)
      self.assertEqual(calls[-1][0], ARBITER_ROLE_TITLE)
      rev_map = cast("dict[str, object]", holistic_report["review_map"])
      self.assertEqual(rev_map["architectural_notes"], ["Vetoed local DRY getter leak on Space."])
