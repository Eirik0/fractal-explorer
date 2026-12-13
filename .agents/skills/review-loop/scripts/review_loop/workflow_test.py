"""Tests for async run_review orchestration, dual-mode Macro/Arbiter stages, and Pass-2 deltas."""

import asyncio
import io
import json
import sys
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import cast

import pytest

from review_loop import run_review
from review_loop.arbiter import ARBITER_ROLE_TITLE, MACRO_LENS_ID, MACRO_ROLE_TITLE
from review_loop.decoders import load_json_value
from review_loop.git_test_support import git_commit_all, init_git_repo, run_git_cmd
from review_loop.workflow import ReviewTask


type _ResponderFn = Callable[[str, str], Mapping[str, object]]


def _default_responder(_role: str, prompt: str) -> Mapping[str, object]:
  if MACRO_ROLE_TITLE in prompt:
    return {"challenges": []}
  return {"findings": []}


def _run_mock_review(
  repo: Path,
  args: Mapping[str, object],
  monkeypatch: pytest.MonkeyPatch,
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
  monkeypatch.setattr(sys, "stdout", stdout)
  asyncio.run(run_review(runtime, repo_root=repo))
  return cast("dict[str, object]", load_json_value(stdout.getvalue())), spawned


def test_run_review_routes_dual_mode_bypasses_clean_arbiter_and_recovers_pass2_snapshot(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  (repo / "Cargo.lock").write_text("v1\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "update-ci-and-ui")
  (repo / "Cargo.lock").write_text("v2\n", encoding="utf-8")
  lock_report, lock_calls = _run_mock_review(
    repo, {"base": "HEAD", "user_goal": "Lockfile update"}, monkeypatch
  )
  assert lock_report["status"] == "clean"
  assert lock_report["active_lenses"] == []
  assert lock_calls == []

  (repo / "justfile").write_text(
    "check:\n  cargo nextest run --locked --workspace\n", encoding="utf-8"
  )
  git_commit_all(repo, "Update justfile")
  single_report, single_calls = _run_mock_review(
    repo, {"base": "main...", "user_goal": "Single commit check"}, monkeypatch
  )
  assert single_report["active_lenses"] == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ci-build-tooling",
    MACRO_LENS_ID,
  ]
  assert single_report["macro_active"] is True
  assert single_report["arbiter_ran"] is False
  assert "## Branch Commit Chain" not in single_calls[0][1]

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
    monkeypatch,
  )
  assert report["status"] == "clean"
  assert len(branch_calls) == 5
  assert "## Branch Commit Chain (2)" in branch_calls[0][1]

  core_dir = repo / "crates" / "fractal_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "cartesian_space.rs").write_text(
    "pub fn image_size() -> u32 { 1 }\n", encoding="utf-8"
  )
  r2_report, r2_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "CI and UI update",
      "prior_fixes": "Adjusted CSS margin.",
      "focus_files": (
        "fractal-explorer-ui/src/style.css, crates/fractal_core/src/cartesian_space.rs"
      ),
    },
    monkeypatch,
    trajectory_steps=[
      {"output": f"Logs:\n- Base=HEAD@{{1}}\nOutput:\n{json.dumps(report)}\nFooter: done"}
    ],
  )
  assert r2_report["macro_active"] is False
  assert len(r2_calls) == 4
  assert "Round 2 convergence mode" in r2_calls[0][1]
  assert "Pass 1 -> Pass 2 Structural & Governance Delta" in r2_calls[0][1]
  assert "image_size()" in r2_calls[0][1]


def test_stage2_arbiter_executes_when_stage1_has_findings_and_suppresses_on_step_scope(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "fractal_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "feature-step")
  (core_dir / "space.rs").write_text("pub struct Space;\npub fn transform() {}\n", encoding="utf-8")

  step_report, _ = _run_mock_review(
    repo, {"base": "HEAD", "model": "flash", "user_goal": "Step check"}, monkeypatch
  )
  assert step_report["macro_active"] is False
  assert step_report["arbiter_ran"] is False
  assert MACRO_LENS_ID not in cast("list[str]", step_report["active_lenses"])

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
            "resolution_mode": "single_axis_commit",
            "severity": "medium",
            "file": "crates/fractal_core/src/space.rs",
            "title": "Choose transform ownership",
            "question": "Where should viewport transform state live?",
            "invariant_or_reachability": "Viewport update",
            "why": "API trade-off",
            "specimen": "pub fn transform() {}",
            "options": [
              {
                "label": "(Recommended) Keep transform on Space.",
                "mechanics": "Pure method on Space value struct.",
                "pros": "Keeps coordinate math pure and directly testable.",
                "cons": "Passes viewport dimensions explicitly at call sites.",
              },
              {
                "label": "Move transform into coordinator",
                "mechanics": "Method on stateful RenderCoordinator.",
                "pros": "Reads cached viewport fields directly.",
                "cons": "Couples pure geometry math to scheduling state.",
              },
            ],
            "recommendation_sacrifice": "Requires passing viewport dimensions at call sites.",
            "promote_to": "none",
          }
        ],
        "architectural_notes": ["Preserved pure Space ownership on step pass."],
      }
    return {"findings": []}

  step_dec_report, step_dec_calls = _run_mock_review(
    repo,
    {
      "base": "HEAD",
      "model": "flash",
      "macro_model": "pro",
      "user_goal": "Step check with decision",
    },
    monkeypatch,
    responder=step_decision_responder,
  )
  assert step_dec_report["macro_active"] is False
  assert step_dec_report["arbiter_ran"] is True
  assert step_dec_calls[-1][0] == ARBITER_ROLE_TITLE
  step_decs = cast("list[dict[str, object]]", step_dec_report["needs_decision"])
  assert step_decs[0]["question"] == "Where should viewport transform state live?"

  r2_clean_report, _ = _run_mock_review(
    repo,
    {
      "base": "HEAD",
      "prior_fixes": "Resolved transform ownership.",
      "user_goal": "Pass 2 convergence",
    },
    monkeypatch,
    trajectory_steps=[{"output": json.dumps(step_dec_report)}],
  )
  assert r2_clean_report["arbiter_ran"] is False
  r2_map = cast("dict[str, object]", r2_clean_report["review_map"])
  assert r2_map["architectural_notes"] == ["Preserved pure Space ownership on step pass."]
