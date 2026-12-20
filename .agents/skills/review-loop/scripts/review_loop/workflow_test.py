"""Tests for workflow Stage-0/1/2 orchestration, JSON CLI subcommands, and Pass-2 deltas."""

import io
import json
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop import workflow
from review_loop.arbiter.arbitrate import ARBITER_ROLE_TITLE
from review_loop.arbiter.macro import MACRO_LENS_ID, MACRO_ROLE_TITLE
from review_loop.decoders import load_json_value
from review_loop.git_diff import MAX_INLINE_DIFF_CHARS
from review_loop.git_test_support import git_commit_all, init_git_repo, run_git_cmd


type _ResponderFn = Callable[[str, str], Mapping[str, object]]


def test_workflow_cli_rejects_bad_usage_and_drives_prepare_aggregate_arbitrate(
  tmp_path: Path,
) -> None:
  err = io.StringIO()
  assert workflow.run_cli(["--bad"], err_stream=err) == 2
  assert "Usage:" in err.getvalue()

  missing_root_err = io.StringIO()
  assert workflow.run_cli(["prepare", "--root"], err_stream=missing_root_err) == 2

  bad_json_err = io.StringIO()
  assert (
    workflow.run_cli(
      ["prepare"],
      in_stream=io.StringIO("[1, 2]"),
      out_stream=io.StringIO(),
      err_stream=bad_json_err,
    )
    == 2
  )
  assert "JSON object" in bad_json_err.getvalue()

  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")
  run_git_cmd(repo, "switch", "-c", "cli-subcommands")
  (core_dir / "space.rs").write_text("pub struct Space;\npub fn step() {}\n", encoding="utf-8")

  prep_out = io.StringIO()
  assert (
    workflow.run_cli(
      ["prepare", "--root", str(repo)],
      in_stream=io.StringIO(json.dumps({"args": {"base": "HEAD", "model": "flash"}})),
      out_stream=prep_out,
    )
    == 0
  )
  prep = cast("dict[str, object]", load_json_value(prep_out.getvalue()))
  assert prep["done"] is False
  tasks = cast("list[Mapping[str, object]]", prep["tasks"])

  stage1_results: list[Mapping[str, object]] = [
    {
      "findings": [
        {
          "disposition": "needs_decision",
          "severity": "medium",
          "file": "crates/app_core/src/space.rs",
          "line_start": 1,
          "line_end": 2,
          "symbol": "step",
          "title": "Step signature",
          "reachability": "step()",
          "why": "API trade-off",
          "recommendation": "Keep step pure.",
        }
      ]
    }
    if "simplification-architecture" in str(task["role_title"])
    else {"findings": []}
    for task in tasks
  ]
  agg_out = io.StringIO()
  assert (
    workflow.run_cli(
      ["aggregate", "--root", str(repo)],
      in_stream=io.StringIO(json.dumps({"state": prep["state"], "stage1_results": stage1_results})),
      out_stream=agg_out,
    )
    == 0
  )
  agg = cast("dict[str, object]", load_json_value(agg_out.getvalue()))
  assert agg["done"] is False

  arb_out = io.StringIO()
  assert (
    workflow.run_cli(
      ["arbitrate", "--root", str(repo)],
      in_stream=io.StringIO(
        json.dumps(
          {
            "arbiter_state": agg["arbiter_state"],
            "arbiter_result": {
              "vetoed_ids": ["D1"],
              "promoted_auto_fixes": [],
              "decisions": [],
              "architectural_notes": ["CLI arbitration clean."],
            },
          }
        )
      ),
      out_stream=arb_out,
    )
    == 0
  )
  final = cast("dict[str, object]", load_json_value(arb_out.getvalue()))
  report = cast("dict[str, object]", final["report"])
  assert report["status"] == "clean"
  assert report["vetoed_count"] == 1


def test_prepare_aggregate_routes_dual_mode_bypasses_clean_arbiter_and_recovers_pass2_snapshot(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  (repo / "Cargo.lock").write_text("v1\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "update-ci-and-ui")
  (repo / "Cargo.lock").write_text("v2\n", encoding="utf-8")
  lock_report, lock_calls = _run_mock_review(repo, {"base": "HEAD", "user_goal": "Lockfile update"})
  assert lock_report["status"] == "clean"
  assert lock_report["active_lenses"] == []
  assert lock_calls == []

  (repo / "justfile").write_text(
    "check:\n  cargo nextest run --locked --workspace\n", encoding="utf-8"
  )
  git_commit_all(repo, "Update justfile")
  single_report, single_calls = _run_mock_review(
    repo, {"base": "main...", "user_goal": "Single commit check"}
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

  ui_dir = repo / "web-ui" / "src"
  ui_dir.mkdir(parents=True)
  (ui_dir / "style.css").write_text("body { margin: 0; }\n", encoding="utf-8")
  git_commit_all(repo, "Add UI style")
  report, branch_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "CI and UI update",
      "approved_decisions": ["Use CSS custom properties", "Keep justfile recipe names"],
      "focus_files": ["web-ui/src/style.css"],
    },
  )
  assert report["status"] == "clean"
  assert len(branch_calls) == 5
  assert "## Branch Commit Chain (2)" in branch_calls[0][1]

  (ui_dir / "style.css").write_text("body { margin: 1px; }\n", encoding="utf-8")
  local_r2_report, local_r2_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "CI and UI update",
      "approved_decisions": ["Use CSS custom properties"],
      "prior_fixes": "Adjusted CSS margin.",
      "focus_files": "web-ui/src/style.css",
    },
    trajectory_steps=[
      {"output": f"Logs:\n- Base=HEAD@{{1}}\nOutput:\n{json.dumps(report)}\nFooter: done"}
    ],
    ask_steps=[
      {
        "question": "Which CSS token strategy should we adopt?",
        "output": "Duration: 4s\nA1: (Recommended) Use CSS custom properties",
      }
    ],
  )
  assert local_r2_report["macro_active"] is False
  assert len(local_r2_calls) == 3
  assert "Round 2 convergence mode" in local_r2_calls[0][1]
  assert "Session-Verified `ask_question` Transcript" in local_r2_calls[0][1]

  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "cartesian_space.rs").write_text(
    "pub fn image_size() -> u32 { 1 }\n", encoding="utf-8"
  )
  r2_report, r2_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "CI and UI update",
      "prior_fixes": "Added cartesian_space helper.",
      "focus_files": "web-ui/src/style.css",
    },
    trajectory_steps=[
      {"output": f"Logs:\n- Base=HEAD@{{1}}\nOutput:\n{json.dumps(report)}\nFooter: done"}
    ],
  )
  assert r2_report["macro_active"] is True
  assert "systems-concurrency-math" in cast("list[str]", r2_report["active_lenses"])
  assert MACRO_LENS_ID in cast("list[str]", r2_report["active_lenses"])
  assert len(r2_calls) == 5
  assert "Round 2 convergence mode" in r2_calls[0][1]
  assert "Pass 1 -> Pass 2 Structural & Governance Delta" in r2_calls[0][1]
  assert "image_size()" in r2_calls[0][1]


def test_stage2_arbiter_executes_when_stage1_has_findings_and_suppresses_on_step_scope(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "feature-step")
  (core_dir / "space.rs").write_text("pub struct Space;\npub fn transform() {}\n", encoding="utf-8")

  step_report, _ = _run_mock_review(
    repo, {"base": "HEAD", "model": "flash", "user_goal": "Step check"}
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
            "file": "crates/app_core/src/space.rs",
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
            "file": "crates/app_core/src/space.rs",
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
    trajectory_steps=[{"output": json.dumps(step_dec_report)}],
  )
  assert r2_clean_report["arbiter_ran"] is False
  r2_map = cast("dict[str, object]", r2_clean_report["review_map"])
  assert r2_map["architectural_notes"] == ["Preserved pure Space ownership on step pass."]


def test_round2_expands_untouched_1hop_importers_preserves_ask_transcript_and_headers_arbiter_delta(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  (repo / "project.toml").write_text(
    '[project]\nname = "demo"\n\n[review]\n'
    '[[contracts]]\noutput = "web-ui/src/protocol_client.ts"\n'
    'sources = ["crates/app_core/src/wire_codec.rs"]\n',
    encoding="utf-8",
  )
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "wire_codec.rs").write_text("pub fn encode() -> u8 { 1 }\n", encoding="utf-8")
  (core_dir / "consumer.rs").write_text(
    "use crate::wire_codec;\npub fn call() -> u8 { wire_codec::encode() }\n",
    encoding="utf-8",
  )
  ui_dir = repo / "web-ui" / "src"
  ui_dir.mkdir(parents=True)
  (ui_dir / "view.ts").write_text(
    'import { FrameMsg } from "./protocol_client.ts";\nexport const v = 1;\n',
    encoding="utf-8",
  )
  (repo / "justfile").write_text("check:\n  echo ok\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "round2-1hop")
  (repo / "justfile").write_text(
    "# Mentions wire_codec in diff prose only\ncheck:\n  echo ok\n", encoding="utf-8"
  )
  (core_dir / "wire_codec.rs").write_text("pub fn encode() -> u8 { 2 }\n", encoding="utf-8")
  git_commit_all(repo, "round1")

  pass1_report, _ = _run_mock_review(repo, {"base": "main...", "user_goal": "Wire update"})

  (core_dir / "wire_codec.rs").write_text(
    "pub fn encode() -> u8 { 3 }\npub fn decode() -> u8 { 0 }\n", encoding="utf-8"
  )

  def round2_arbiter_responder(role: str, _prompt: str) -> Mapping[str, object]:
    if "simplification-architecture" in role:
      return {
        "findings": [
          {
            "disposition": "needs_decision",
            "severity": "medium",
            "file": "crates/app_core/src/wire_codec.rs",
            "line_start": 1,
            "line_end": 2,
            "symbol": "decode",
            "title": "Decode return contract",
            "reachability": "decode()",
            "why": "Contract choice",
            "recommendation": "Return typed enum.",
          }
        ]
      }
    if role == ARBITER_ROLE_TITLE:
      return {
        "vetoed_ids": ["D1"],
        "promoted_auto_fixes": [],
        "decisions": [],
        "architectural_notes": ["Round 2 arbiter verified delta header."],
      }
    if MACRO_ROLE_TITLE in role:
      return {"challenges": []}
    return {"findings": []}

  r2_report, r2_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "Wire update",
      "prior_fixes": "Added decode() to wire_codec.",
      "focus_files": ["crates/app_core/src/wire_codec.rs"],
    },
    responder=round2_arbiter_responder,
    trajectory_steps=[{"output": json.dumps(pass1_report)}],
    ask_steps=[
      {
        "question": "Keep wire_codec zero-copy?",
        "output": "Duration: 3s\nA1: (Recommended) Yes",
      }
    ],
  )
  assert r2_report["arbiter_ran"] is True
  active_lenses = cast("list[str]", r2_report["active_lenses"])
  assert "systems-concurrency-math" in active_lenses
  assert "ui-layout-css-a11y" in active_lenses
  assert "ci-build-tooling" not in active_lenses

  tactical_prompt = r2_calls[0][1]
  assert "Session-Verified `ask_question` Transcript" in tactical_prompt
  assert "Keep wire_codec zero-copy?" in tactical_prompt
  assert "### Expanded Round 2 Focus & 1-Hop Dependents" in tactical_prompt
  assert "`crates/app_core/src/consumer.rs`" in tactical_prompt
  assert "`web-ui/src/protocol_client.ts`" in tactical_prompt
  assert "`web-ui/src/view.ts`" in tactical_prompt
  assert (
    "`justfile`"
    not in tactical_prompt.split("### Expanded Round 2 Focus", 1)[1].split("\n## ", 1)[0]
  )

  arbiter_role, arbiter_prompt = r2_calls[-1]
  assert arbiter_role == ARBITER_ROLE_TITLE
  r2_header_idx = arbiter_prompt.index("## Round 2 Convergence Context")
  delta_idx = arbiter_prompt.index("## Pass 1 -> Pass 2 Structural & Governance Delta")
  stage1_idx = arbiter_prompt.index("## Stage-1 Candidates")
  assert r2_header_idx < delta_idx < stage1_idx
  assert "`crates/app_core/src/consumer.rs`" in arbiter_prompt


def test_round2_workflow_slices_diff_reclaims_budget_and_omits_settled_files(
  tmp_path: Path,
) -> None:
  repo, target_file = _seed_r2_slicing_repo(tmp_path)

  pass1_report, pass1_calls = _run_mock_review(
    repo, {"base": "main...", "user_goal": "Core and settings update"}
  )
  pass1_omitted = cast("list[str]", pass1_report["omitted_files"])
  assert "crates/app_core/src/bbb_settled_overflow.rs" in pass1_omitted
  assert "crates/app_core/src/zzz_target_fix.rs" in pass1_omitted
  pass1_prompt = pass1_calls[0][1]
  assert "## Files Omitted from Inline Diff" in pass1_prompt
  assert (
    "crates/app_core/src/zzz_target_fix.rs"
    in pass1_prompt.split("## Files Omitted from Inline Diff", 1)[1].split("\n## ", 1)[0]
  )

  target_file.write_text(
    "pub fn compute() -> u32 { 99 }\n" + ("pub const PAD: u32 = 1;\n" * 450),
    encoding="utf-8",
  )
  pass2_report, pass2_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "Core and settings update",
      "prior_fixes": "Updated compute() return value in zzz_target_fix.rs.",
      "focus_files": ["crates/app_core/src/zzz_target_fix.rs"],
    },
    trajectory_steps=[{"output": json.dumps(pass1_report)}],
  )
  assert pass2_report["omitted_files"] == []
  pass2_prompt = pass2_calls[0][1]
  assert "## Files Omitted from Inline Diff" not in pass2_prompt

  touched = pass2_prompt.split("## Touched Files (4)\n", 1)[1].split("\n## ", 1)[0]
  assert "- crates/app_core/src/aaa_settled_big.rs" in touched
  assert "- crates/app_core/src/bbb_settled_overflow.rs" in touched
  assert "- crates/app_core/src/zzz_target_fix.rs" in touched
  assert "- web-ui/src/settings/settled_panel.ts" in touched

  diff_body = pass2_prompt.split("## Unified Diff\n", 1)[1].split("\n## Scoped Neighborhood", 1)[0]
  assert "pub fn compute() -> u32 { 99 }" in diff_body
  assert "SETTLED_0001" not in diff_body
  assert "settled_panel.ts" not in diff_body

  neighborhood = pass2_prompt.split("## Scoped Neighborhood Files", 1)[1]
  assert "- crates/app_core/src/sibling_helper.rs" in neighborhood
  assert "- crates/app_core/src/caller.rs" not in neighborhood
  assert "settled_neighbor.ts" not in neighborhood


def test_round2_greedy_packing_inversion_retains_omitted_role_and_loc_summary(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  for stem in ("a_settled_40k.rs", "b_focus_50k.rs", "c_focus_20k.rs"):
    (core_dir / stem).write_text("pub const INIT: u32 = 0;\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "pack-inversion")
  (core_dir / "a_settled_40k.rs").write_text(
    "".join(f"pub const A_{i:04d}: u32 = {i};\n" for i in range(1_300)),
    encoding="utf-8",
  )
  (core_dir / "b_focus_50k.rs").write_text(
    "".join(f"pub const B_{i:04d}: u32 = {i};\n" for i in range(1_600)),
    encoding="utf-8",
  )
  (core_dir / "c_focus_20k.rs").write_text(
    "".join(f"pub const C_{i:04d}: u32 = {i};\n" for i in range(700)),
    encoding="utf-8",
  )
  git_commit_all(repo, "three large files")

  pass1_report, _ = _run_mock_review(repo, {"base": "main...", "user_goal": "Pack test"})
  pass1_omitted = cast("list[str]", pass1_report["omitted_files"])
  assert pass1_omitted == ["crates/app_core/src/b_focus_50k.rs"]

  pass2_report, pass2_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "Pack test",
      "prior_fixes": "Focused on b and c.",
      "focus_files": [
        "crates/app_core/src/b_focus_50k.rs",
        "crates/app_core/src/c_focus_20k.rs",
      ],
    },
    trajectory_steps=[{"output": json.dumps(pass1_report)}],
  )
  assert pass2_report["omitted_files"] == ["crates/app_core/src/c_focus_20k.rs"]
  pass2_prompt = pass2_calls[0][1]
  omitted_block = pass2_prompt.split("## Files Omitted from Inline Diff", 1)[1].split("\n## ", 1)[0]
  assert "crates/app_core/src/c_focus_20k.rs [prod," in omitted_block
  assert "LoC" in omitted_block


def _seed_r2_slicing_repo(tmp_path: Path) -> tuple[Path, Path]:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "aaa_settled_big.rs").write_text("pub const V: u32 = 0;\n", encoding="utf-8")
  (core_dir / "bbb_settled_overflow.rs").write_text("pub const W: u32 = 0;\n", encoding="utf-8")
  (core_dir / "sibling_helper.rs").write_text("pub fn helper() -> u32 { 1 }\n", encoding="utf-8")
  target_file = core_dir / "zzz_target_fix.rs"
  target_file.write_text("pub fn compute() -> u32 { 1 }\n", encoding="utf-8")
  (core_dir / "caller.rs").write_text(
    "use crate::zzz_target_fix;\npub fn run() -> u32 { zzz_target_fix::compute() }\n",
    encoding="utf-8",
  )
  ui_dir = repo / "web-ui" / "src" / "settings"
  ui_dir.mkdir(parents=True)
  (ui_dir / "settled_panel.ts").write_text("export const panel = 1;\n", encoding="utf-8")
  (ui_dir / "settled_neighbor.ts").write_text("export const neighbor = 1;\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "r2-diff-slicing")
  big_body = "".join(f"pub const SETTLED_{i:04d}: u32 = {i};\n" for i in range(1_600))
  assert 50_000 < len(big_body) < MAX_INLINE_DIFF_CHARS - 5_000
  (core_dir / "aaa_settled_big.rs").write_text(big_body, encoding="utf-8")
  (core_dir / "bbb_settled_overflow.rs").write_text(
    "".join(f"pub const OVERFLOW_{i:04d}: u32 = {i};\n" for i in range(400)),
    encoding="utf-8",
  )
  target_file.write_text(
    "pub fn compute() -> u32 { 2 }\n" + ("pub const PAD: u32 = 1;\n" * 450),
    encoding="utf-8",
  )
  (ui_dir / "settled_panel.ts").write_text("export const panel = 2;\n", encoding="utf-8")
  git_commit_all(repo, "round1 changes")
  return repo, target_file


def _run_mock_review(
  repo: Path,
  args: Mapping[str, object],
  *,
  responder: _ResponderFn | None = None,
  trajectory_steps: Sequence[Mapping[str, object]] = (),
  ask_steps: Sequence[Mapping[str, object]] = (),
) -> tuple[dict[str, object], list[tuple[str, str]]]:
  active_responder = _default_responder if responder is None else responder
  spawned: list[tuple[str, str]] = []
  prep = workflow.prepare_stage1(args, trajectory_steps, repo_root=repo, ask_steps=ask_steps)
  if bool(prep.get("done")):
    return cast("dict[str, object]", prep["report"]), spawned

  raw_tasks = cast("Sequence[Mapping[str, object]]", prep["tasks"])
  results: list[Mapping[str, object]] = []
  for task in raw_tasks:
    role = str(task["role_title"])
    prompt = str(task["prompt"])
    spawned.append((role, prompt))
    results.append(active_responder(role, prompt))

  agg = workflow.aggregate_stage1(
    cast("Mapping[str, object]", prep["state"]),
    results,
    repo_root=repo,
  )
  if bool(agg.get("done")):
    final = agg
  else:
    arb_task = cast("Mapping[str, object]", agg["arbiter_task"])
    arb_role = str(arb_task["role_title"])
    arb_prompt = str(arb_task["prompt"])
    spawned.append((arb_role, arb_prompt))
    arb_res = active_responder(arb_role, arb_prompt)
    final = workflow.finalize_arbitration(
      cast("Mapping[str, object]", agg["arbiter_state"]),
      arb_res,
      repo_root=repo,
    )
  return cast("dict[str, object]", final["report"]), spawned


def _default_responder(_role: str, prompt: str) -> Mapping[str, object]:
  if MACRO_ROLE_TITLE in prompt:
    return {"challenges": []}
  return {"findings": []}
