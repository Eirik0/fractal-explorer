"""Tests for workflow Stage-0/1/2 orchestration, .cache/ Pass-1 state, and Pass-2 deltas."""

import io
import json
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop import workflow
from review_loop.arbiter.arbitrate import ARBITER_ROLE_TITLE
from review_loop.arbiter.macro import MACRO_LENS_ID, MACRO_ROLE_TITLE
from review_loop.decoders import load_json_value
from review_loop.git_diff import is_valid_git_tree, run_git
from review_loop.testing.git_repo import git_commit_all, init_git_repo, run_git_command


type _ResponderFn = Callable[[str, str], Mapping[str, object]]


def test_workflow_cli_rejects_bad_usage_and_drives_prepare_aggregate_arbitrate(
  tmp_path: Path,
) -> None:
  error = io.StringIO()
  assert workflow.run_cli(["--bad"], error_stream=error) == 2
  assert "Usage:" in error.getvalue()

  missing_root_error = io.StringIO()
  assert workflow.run_cli(["prepare", "--root"], error_stream=missing_root_error) == 2

  bad_json_error = io.StringIO()
  assert (
    workflow.run_cli(
      ["prepare"],
      in_stream=io.StringIO("[1, 2]"),
      out_stream=io.StringIO(),
      error_stream=bad_json_error,
    )
    == 2
  )
  assert "JSON object" in bad_json_error.getvalue()

  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")
  run_git_command(repo, "switch", "-c", "cli-subcommands")
  (core_dir / "space.rs").write_text("pub struct Space;\npub fn step() {}\n", encoding="utf-8")

  prepared_out = io.StringIO()
  assert (
    workflow.run_cli(
      ["prepare", "--root", str(repo)],
      in_stream=io.StringIO(json.dumps({"args": {"base": "HEAD", "model": "flash"}})),
      out_stream=prepared_out,
    )
    == 0
  )
  prepared = cast("dict[str, object]", load_json_value(prepared_out.getvalue()))
  assert prepared["done"] is False
  tasks = cast("list[Mapping[str, object]]", prepared["tasks"])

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
    if "core-correctness-and-verification" in str(task["role_title"])
    else {"findings": []}
    for task in tasks
  ]
  aggregate_out = io.StringIO()
  assert (
    workflow.run_cli(
      ["aggregate", "--root", str(repo)],
      in_stream=io.StringIO(
        json.dumps({"state": prepared["state"], "stage1_results": stage1_results})
      ),
      out_stream=aggregate_out,
    )
    == 0
  )
  aggregate = cast("dict[str, object]", load_json_value(aggregate_out.getvalue()))
  assert aggregate["done"] is False

  arbiter_out = io.StringIO()
  assert (
    workflow.run_cli(
      ["arbitrate", "--root", str(repo)],
      in_stream=io.StringIO(
        json.dumps(
          {
            "arbiter_state": aggregate["arbiter_state"],
            "arbiter_result": {
              "vetoed_ids": ["D1"],
              "promoted_auto_fixes": [],
              "decisions": [],
              "architectural_notes": ["CLI arbitration clean."],
            },
          }
        )
      ),
      out_stream=arbiter_out,
    )
    == 0
  )
  final = cast("dict[str, object]", load_json_value(arbiter_out.getvalue()))
  report = cast("dict[str, object]", final["report"])
  assert report["status"] == "clean"
  assert report["vetoed_count"] == 1

  cache_document = cast(
    "dict[str, object]",
    load_json_value((repo / workflow.PASS1_CACHE_PATH).read_text(encoding="utf-8")),
  )
  entries = cast("list[dict[str, object]]", cache_document["entries"])
  assert entries[0]["branch"] == "cli-subcommands"
  assert is_valid_git_tree(repo, str(entries[0]["pass1_tree_sha"]))
  snapshot = cast("dict[str, object]", entries[0]["digest_snapshot"])
  assert snapshot["architectural_notes"] == ["CLI arbitration clean."]


def test_pass1_cache_drives_exact_pass2_tree_diff_compact_ask_transcript_and_macro_trigger(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  (repo / "Cargo.lock").write_text("v1\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_command(repo, "switch", "-c", "update-ci-and-ui")
  (repo / "Cargo.lock").write_text("v2\n", encoding="utf-8")
  lock_report, lock_calls = _run_mock_review(repo, {"base": "HEAD", "user_goal": "Lockfile update"})
  assert lock_report["status"] == "clean"
  assert lock_report["active_lenses"] == []
  assert lock_calls == []

  (repo / "justfile").write_text(
    "check:\n  cargo nextest run --locked --workspace\n", encoding="utf-8"
  )
  git_commit_all(repo, "Update justfile")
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
    },
    ask_steps=[
      {
        "question": "Which CSS token strategy should we adopt?",
        "output": "Duration: 4s\nA1: (Recommended) Use CSS custom properties",
      }
    ],
  )
  assert local_r2_report["macro_active"] is False
  assert local_r2_report["touched_files"] == ["web-ui/src/style.css"]
  assert "ci-build-packaging" not in cast("list[str]", local_r2_report["active_lenses"])
  assert len(local_r2_calls) == 3
  assert "Round 2 convergence mode" in local_r2_calls[0][1]
  assert "Round 2 exact Pass-1 -> Pass-2 delta diff" in local_r2_calls[0][1]
  assert "justfile" not in local_r2_calls[0][1].split("## Unified Diff", 1)[1]
  assert (
    "- Q: Which CSS token strategy should we adopt? -> A: (Recommended) Use CSS custom properties"
    in local_r2_calls[0][1]
  )
  assert "Duration:" not in local_r2_calls[0][1]
  assert "A1:" not in local_r2_calls[0][1]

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
    },
  )
  assert r2_report["macro_active"] is True
  assert "systems-concurrency-math" in cast("list[str]", r2_report["active_lenses"])
  assert MACRO_LENS_ID in cast("list[str]", r2_report["active_lenses"])
  assert "Pass 1 -> Pass 2 Structural & Governance Delta" in r2_calls[0][1]
  assert "image_size()" in r2_calls[0][1]


def test_round2_stage0_short_circuit_and_force_round2_override(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_command(repo, "switch", "-c", "short-circuit-r2")
  (core_dir / "space.rs").write_text("pub struct Space;\npub fn step() {}\n", encoding="utf-8")
  git_commit_all(repo, "add step")

  def pass1_responder(role: str, _prompt: str) -> Mapping[str, object]:
    if "core-correctness-and-verification" in role:
      return {
        "findings": [
          {
            "disposition": "needs_decision",
            "severity": "low",
            "file": "crates/app_core/src/space.rs",
            "line_start": 1,
            "line_end": 2,
            "symbol": "step",
            "title": "Keep step pure",
            "reachability": "step()",
            "why": "Pure core",
            "recommendation": "Keep pure",
          }
        ]
      }
    if role == ARBITER_ROLE_TITLE:
      return {
        "vetoed_ids": ["D1"],
        "promoted_auto_fixes": [],
        "decisions": [],
        "architectural_notes": ["Preserved pure Space boundary."],
      }
    if MACRO_ROLE_TITLE in role:
      return {"challenges": []}
    return {"findings": []}

  pass1_report, _ = _run_mock_review(
    repo,
    {"base": "main...", "user_goal": "Add step"},
    responder=pass1_responder,
  )
  assert pass1_report["arbiter_ran"] is True

  # Unchanged worktree -> empty_pass2_delta short-circuit.
  empty_r2, empty_calls = _run_mock_review(
    repo, {"base": "main...", "prior_fixes": "No changes yet."}
  )
  assert empty_r2["status"] == "clean"
  assert empty_r2["skipped_reason"] == "empty_pass2_delta"
  assert empty_calls == []
  assert cast("dict[str, object]", empty_r2["review_map"])["architectural_notes"] == [
    "Preserved pure Space boundary."
  ]

  # Non-proof docs + dictionary edits -> non_logic_pass2_delta short-circuit.
  (repo / "README.md").write_text("# Updated docs\n", encoding="utf-8")
  dictionary_dir = repo / "tools" / "dictionaries"
  dictionary_dir.mkdir(parents=True)
  (dictionary_dir / "domain.txt").write_text("subpixel\n", encoding="utf-8")
  doc_r2, doc_calls = _run_mock_review(
    repo, {"base": "main...", "prior_fixes": "Updated README and dictionary."}
  )
  assert doc_r2["status"] == "clean"
  assert doc_r2["skipped_reason"] == "non_logic_pass2_delta"
  assert doc_calls == []
  assert cast("dict[str, object]", doc_r2["review_map"])["architectural_notes"] == [
    "Preserved pure Space boundary."
  ]

  # force_round2: true overrides the non-logic short-circuit.
  forced_r2, forced_calls = _run_mock_review(
    repo,
    {"base": "main...", "prior_fixes": "Updated README.", "force_round2": True},
  )
  assert "skipped_reason" not in forced_r2
  assert len(forced_calls) > 0

  # Specialist-owned markdown (docs/proofs/**, .agents/**) and test files never short-circuit.
  for relative_path, content in (
    ("docs/proofs/math_01.md", "# Proof\n"),
    (".agents/review_overlay.md", "# Overlay\n"),
    ("crates/app_core/src/space_test.rs", "#[test]\nfn ok() {}\n"),
  ):
    probe_file = repo / relative_path
    probe_file.parent.mkdir(parents=True, exist_ok=True)
    probe_file.write_text(content, encoding="utf-8")
    probe_r2, probe_calls = _run_mock_review(
      repo, {"base": "main...", "prior_fixes": f"Updated {relative_path}."}
    )
    assert "skipped_reason" not in probe_r2, relative_path
    assert len(probe_calls) > 0, relative_path
    probe_file.unlink()


def test_round2_gracefully_falls_back_when_cache_missing_mismatched_or_gc_invalid(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_command(repo, "switch", "-c", "fallback-check")
  (core_dir / "space.rs").write_text("pub struct Space;\npub fn step() {}\n", encoding="utf-8")
  git_commit_all(repo, "add step")

  # Missing cache falls back cleanly to full-branch diff.
  missing_r2, missing_calls = _run_mock_review(
    repo, {"base": "main...", "prior_fixes": "Applied fix without cache."}
  )
  assert missing_r2["touched_files"] == ["crates/app_core/src/space.rs"]
  assert "Round 2 exact Pass-1 -> Pass-2 delta diff" not in missing_calls[0][1]

  # Invalid / GC'd pass1_tree_sha falls back cleanly while still restoring digest_snapshot notes.
  base_rev = run_git(repo, "merge-base", "main", "HEAD").strip()
  cache_path = repo / workflow.PASS1_CACHE_PATH
  cache_path.parent.mkdir(parents=True, exist_ok=True)
  cache_path.write_text(
    json.dumps(
      {
        "entries": [
          {
            "branch": "fallback-check",
            "base_rev": base_rev,
            "pass1_tree_sha": "deadbeef" * 5,
            "digest_snapshot": {
              "base_rev": base_rev,
              "architectural_notes": ["Preserved even when tree GC'd."],
            },
          }
        ]
      }
    ),
    encoding="utf-8",
  )
  gc_r2, gc_calls = _run_mock_review(
    repo, {"base": "main...", "prior_fixes": "Applied fix after git gc."}
  )
  assert gc_r2["touched_files"] == ["crates/app_core/src/space.rs"]
  assert "Round 2 exact Pass-1 -> Pass-2 delta diff" not in gc_calls[0][1]
  assert cast("dict[str, object]", gc_r2["review_map"])["architectural_notes"] == [
    "Preserved even when tree GC'd."
  ]


def test_round2_exact_delta_populates_scoped_neighborhood_with_one_hop_untouched_callers(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  sub_dir = repo / "crates" / "app_core" / "src" / "sub"
  sub_dir.mkdir(parents=True)
  (sub_dir / "module_a.rs").write_text("pub fn compute() -> u32 { 1 }\n", encoding="utf-8")
  (sub_dir / "module_b.rs").write_text(
    "use super::module_a::compute;\npub fn caller() -> u32 { compute() }\n",
    encoding="utf-8",
  )
  parent_dir = repo / "crates" / "app_core" / "src"
  (parent_dir / "parent_caller.rs").write_text(
    "pub fn outer_caller() -> u32 { sub::module_a::compute() }\n",
    encoding="utf-8",
  )
  unrelated_dir = repo / "crates" / "other_crate" / "src"
  unrelated_dir.mkdir(parents=True)
  (unrelated_dir / "unrelated.rs").write_text("pub fn noop() {}\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_command(repo, "switch", "-c", "round2-neighborhood")
  (sub_dir / "module_a.rs").write_text("pub fn compute() -> u32 { 2 }\n", encoding="utf-8")
  (sub_dir / "module_b.rs").write_text(
    "use super::module_a::compute;\npub fn caller() -> u32 { compute() + 1 }\n",
    encoding="utf-8",
  )
  git_commit_all(repo, "update module_a and module_b")

  pass1_report, _ = _run_mock_review(
    repo,
    {"base": "main...", "user_goal": "Update compute and its caller"},
  )
  assert pass1_report["status"] == "clean"

  # Pass-1 fix touches only module_a.rs; untouched 1-hop callers (settled Pass-1 sibling
  # module_b.rs and parent-directory parent_caller.rs) must populate Scoped Neighborhood Files.
  (sub_dir / "module_a.rs").write_text("pub fn compute() -> u32 { 3 }\n", encoding="utf-8")
  r2_report, r2_calls = _run_mock_review(
    repo,
    {
      "base": "main...",
      "user_goal": "Update compute and its caller",
      "prior_fixes": "Adjusted module_a return value.",
    },
  )
  assert r2_report["touched_files"] == ["crates/app_core/src/sub/module_a.rs"]
  assert len(r2_calls) == 3

  for _role, prompt in r2_calls:
    assert "Round 2 exact Pass-1 -> Pass-2 delta diff" in prompt
    unified_diff_section, neighborhood_section = prompt.split("## Scoped Neighborhood Files", 1)
    assert "crates/app_core/src/sub/module_a.rs" in unified_diff_section
    assert "module_b.rs" not in unified_diff_section.split("## Unified Diff", 1)[1]
    assert "- crates/app_core/src/sub/module_b.rs" in neighborhood_section
    assert "- crates/app_core/src/parent_caller.rs" in neighborhood_section
    assert "crates/other_crate/src/unrelated.rs" not in neighborhood_section


def test_lockfile_edits_never_spawn_empty_diff_specialists(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  git_commit_all(repo, "init")
  run_git_command(repo, "switch", "-c", "lockfile-routing")

  tarski_dir = repo / "tools" / "tarski"
  tarski_dir.mkdir(parents=True)
  (tarski_dir / "Cargo.lock").write_text("v1\n", encoding="utf-8")
  (repo / "mise.lock").write_text("v1\n", encoding="utf-8")
  source_dir = repo / "crates" / "app_core" / "src"
  source_dir.mkdir(parents=True)
  (source_dir / "lock_check.rs").write_text("pub const X: u32 = 1;\n", encoding="utf-8")

  report, _ = _run_mock_review(
    repo, {"base": "HEAD", "model": "flash", "user_goal": "Core edit with lockfiles"}
  )
  assert report["active_lenses"] == [
    "core-correctness-and-verification",
    "subtractive-simplification",
    "systems-concurrency-math",
  ]


def _run_mock_review(
  repo: Path,
  args: Mapping[str, object],
  *,
  responder: _ResponderFn | None = None,
  ask_steps: Sequence[Mapping[str, object]] = (),
) -> tuple[dict[str, object], list[tuple[str, str]]]:
  active_responder = _default_responder if responder is None else responder
  spawned: list[tuple[str, str]] = []
  prepared = workflow.prepare_stage1(args, repo_root=repo, ask_steps=ask_steps)
  if bool(prepared.get("done")):
    return cast("dict[str, object]", prepared["report"]), spawned

  raw_tasks = cast("Sequence[Mapping[str, object]]", prepared["tasks"])
  results: list[Mapping[str, object]] = []
  for task in raw_tasks:
    role = str(task["role_title"])
    prompt = str(task["prompt"])
    spawned.append((role, prompt))
    results.append(active_responder(role, prompt))

  aggregate = workflow.aggregate_stage1(
    cast("Mapping[str, object]", prepared["state"]),
    results,
    repo_root=repo,
  )
  if bool(aggregate.get("done")):
    final = aggregate
  else:
    arbiter_task = cast("Mapping[str, object]", aggregate["arbiter_task"])
    arbiter_role = str(arbiter_task["role_title"])
    arbiter_prompt = str(arbiter_task["prompt"])
    spawned.append((arbiter_role, arbiter_prompt))
    arbiter_result = active_responder(arbiter_role, arbiter_prompt)
    final = workflow.finalize_arbitration(
      cast("Mapping[str, object]", aggregate["arbiter_state"]),
      arbiter_result,
      repo_root=repo,
    )
  return cast("dict[str, object]", final["report"]), spawned


def _default_responder(_role: str, prompt: str) -> Mapping[str, object]:
  if MACRO_ROLE_TITLE in prompt:
    return {"challenges": []}
  return {"findings": []}
