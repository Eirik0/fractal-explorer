"""Tests for Stage-1 Macro Critic triggers and Stage-2 Chief-Architect Arbiter conflict resolution."""

import unittest

from review_loop.arbiter import (
  Stage1Candidates,
  apply_arbitration,
  build_arbiter_prompt,
  build_macro_prompt,
  index_stage1_candidates,
  resolve_review_scope,
  should_run_macro_critic,
)
from review_loop.digest import DigestSnapshot, FileDelta, StructuralDigest
from review_loop.git_diff import DiffBundle


def _sample_digest(*, source_count: int = 1, pub_sigs: tuple[str, ...] = ()) -> StructuralDigest:
  deltas = tuple(
    FileDelta(
      path=f"crates/fractal_core/src/f{i}.rs",
      label=f"crates/fractal_core/src/f{i}.rs",
      role="prod",
      added_lines=5,
      deleted_lines=1,
      before_loc=20,
      after_loc=24,
    )
    for i in range(source_count)
  )
  return StructuralDigest(
    file_deltas=deltas,
    omitted_summaries={},
    commit_seams=(),
    pub_signature_deltas=pub_sigs,
    import_edges=(),
    peer_constants=(),
    workflow_triggers=(),
    roadmap_horizon="## Phase 2\n- [ ] Split",
    governance_delta={},
    snapshot=DigestSnapshot(),
    pass2_delta_markdown="",
    review_map={"reading_order": ["crates/fractal_core/src/f0.rs"], "architectural_notes": []},
    markdown="## Full-Branch Structural & Governance Digest",
  )


class TestArbiter(unittest.TestCase):
  def test_scope_resolution_and_macro_trigger_predicates(self) -> None:
    self.assertEqual(
      resolve_review_scope("", base_ref="HEAD", model="inherit", prior_fixes="", has_branch_commits=False),
      "holistic",
    )
    self.assertEqual(
      resolve_review_scope("", base_ref="HEAD", model="flash", prior_fixes="", has_branch_commits=False),
      "step",
    )
    self.assertEqual(
      resolve_review_scope("", base_ref="HEAD", model="inherit", prior_fixes="", has_branch_commits=True),
      "step",
    )
    self.assertEqual(
      resolve_review_scope("", base_ref="origin/main...", model="inherit", prior_fixes="", has_branch_commits=True),
      "holistic",
    )
    with self.assertRaises(ValueError):
      resolve_review_scope("invalid", base_ref="HEAD", model="inherit", prior_fixes="", has_branch_commits=False)

    small_bundle = DiffBundle(
      changed_files=["crates/fractal_core/src/f0.rs"], file_labels=["f0.rs"], inline_diff="x", omitted_files=[]
    )
    small_digest = _sample_digest(source_count=1)
    self.assertFalse(should_run_macro_critic(small_bundle, small_digest, scope="holistic", prior_fixes=""))
    self.assertTrue(
      should_run_macro_critic(
        small_bundle,
        _sample_digest(source_count=1, pub_sigs=("+ crates/fractal_core/src/f0.rs :: pub fn image_size(&self)",)),
        scope="holistic",
        prior_fixes="",
      )
    )
    self.assertTrue(should_run_macro_critic(small_bundle, _sample_digest(source_count=4), scope="holistic", prior_fixes=""))
    self.assertFalse(
      should_run_macro_critic(small_bundle, _sample_digest(source_count=4), scope="holistic", prior_fixes="Fixed R1")
    )
    self.assertFalse(should_run_macro_critic(small_bundle, _sample_digest(source_count=4), scope="step", prior_fixes=""))

    vite_digest = StructuralDigest(
      file_deltas=(FileDelta("fractal-explorer-ui/vite.config.ts", "vite.config.ts", "prod", 2, 1, 30, 31),),
      omitted_summaries={},
      commit_seams=(),
      pub_signature_deltas=(),
      import_edges=(),
      peer_constants=(),
      workflow_triggers=(),
      roadmap_horizon="",
      governance_delta={},
      snapshot=DigestSnapshot(),
      pass2_delta_markdown="",
      review_map={},
      markdown="",
    )
    self.assertTrue(should_run_macro_critic(small_bundle, vite_digest, scope="holistic", prior_fixes=""))

  def test_arbiter_vetoes_local_dry_regressions_rejects_ungrounded_ids_and_caps_decisions(self) -> None:
    digest = _sample_digest(source_count=2)
    macro_prompt = build_macro_prompt(
      digest, user_goal="Coalesce resize bursts", approved_decisions="- Keep SafeImage authority"
    )
    self.assertIn("Never call `run_command`", macro_prompt)
    self.assertNotIn("checklist.md\n", macro_prompt)

    stage1 = Stage1Candidates(
      auto_fix=[
        {
          "disposition": "auto_fix",
          "severity": "medium",
          "file": "crates/fractal_core/src/cartesian_space.rs",
          "line_start": 55,
          "line_end": 60,
          "symbol": "image_size",
          "title": "Expose CartesianSpace::image_size() to remove ViewportState size field",
          "reachability": "Resize command",
          "why": "Local DRY cleanup",
          "recommendation": "Add pub const fn image_size(&self).",
          "reviewers": ["Lens [simplification-architecture]"],
        },
        {
          "disposition": "auto_fix",
          "severity": "high",
          "file": "crates/fractal_engine/src/render/coordinator.rs",
          "line_start": 10,
          "line_end": 14,
          "symbol": "drain",
          "title": "Unused temporary vector allocation",
          "reachability": "SetSize burst",
          "why": "Allocates per drain",
          "recommendation": "Delete unused Vec.",
          "reviewers": ["Lens [systems-concurrency-math]"],
        },
      ],
      needs_decision=[
        {
          "disposition": "needs_decision",
          "severity": "medium",
          "file": "crates/fractal_server/src/main.rs",
          "line_start": 42,
          "line_end": 48,
          "symbol": "serve_app",
          "title": "Tighten upgrade limit",
          "reachability": "WS upgrade",
          "why": "Bound payload",
          "recommendation": "Cap at 64 KiB.",
          "reviewers": ["Lens [systems-concurrency-math]"],
        }
      ],
      macro_challenges=[
        {
          "severity": "high",
          "scope": ["crates/fractal_server/src/render/renderer.rs", "crates/fractal_engine/src/render.rs"],
          "title": "Work-stealing scheduler stranded in fractal_server ahead of Phase 3 Wasm",
          "invariant_or_phase_collision": "Blocks Phase 3 fractal_wasm reuse",
          "recommendation": "Extract RenderCoordinator into fractal_engine",
          "alternatives": ["Duplicate scheduler in fractal_wasm"],
        }
      ],
    )
    arb_prompt = build_arbiter_prompt(index_stage1_candidates(stage1), digest, user_goal="Split crates", approved_decisions="")
    self.assertIn('"A1"', arb_prompt)
    self.assertIn('"M1"', arb_prompt)

    arbiter_output: dict[str, object] = {
      "vetoed_ids": ["A1", "INVENTED_99"],
      "decisions": [
        {
          "source_ids": ["M1", "D1"],
          "severity": "high",
          "file": "crates/fractal_server/src/render/renderer.rs",
          "related_files": ["crates/fractal_engine/src/render.rs"],
          "title": "Extract runtime-agnostic RenderCoordinator into fractal_engine",
          "invariant_or_reachability": "Phase 3 fractal_wasm requires shared work-stealing scheduler",
          "why": "Leaving work-stealing in fractal_server forces Wasm duplication.",
          "recommendation": "Extract RenderCoordinator into fractal_engine.",
          "alternatives": ["Defer extraction until Phase 3"],
          "promote_to": "struct_or_skill_invariant",
        },
        {
          "source_ids": ["D1"],
          "severity": "high",
          "file": "crates/fractal_server/src/main.rs:42",
          "related_files": ["crates/fractal_server/src/main.rs:48"],
          "title": "Preserve WS upgrade bound",
          "invariant_or_reachability": "WS boundary",
          "why": "Single boundary validation.",
          "recommendation": "Cap WS frame size.",
          "alternatives": ["Keep default"],
          "promote_to": "S0_test_or_lint",
        },
        {
          "source_ids": ["M1"],
          "severity": "medium",
          "file": "crates/fractal_core/src/a.rs",
          "title": "Third decision kept",
          "invariant_or_reachability": "Core",
          "why": "Valid",
          "recommendation": "Do third.",
          "alternatives": [],
          "promote_to": "none",
        },
        {
          "source_ids": ["A2"],
          "severity": "low",
          "file": "crates/fractal_engine/src/render/coordinator.rs",
          "title": "Fourth low-severity decision truncated past cap",
          "invariant_or_reachability": "Drain",
          "why": "Truncated",
          "recommendation": "Should not drop A2 from auto_fix.",
          "alternatives": [],
          "promote_to": "none",
        },
        {
          "source_ids": ["HALLUCINATED_ID"],
          "severity": "high",
          "file": "fake.rs",
          "title": "Hallucinated finding must be dropped",
          "invariant_or_reachability": "None",
          "why": "Ungrounded",
          "recommendation": "Ignore",
          "alternatives": [],
          "promote_to": "none",
        },
      ],
      "architectural_notes": ["SafeImage remains sole pixel-dimension authority."],
    }

    outcome = apply_arbitration(stage1, arbiter_output, base_review_map=digest.review_map)
    self.assertEqual(outcome.vetoed_count, 1)
    self.assertEqual(len(outcome.auto_fix), 1)
    self.assertEqual(outcome.auto_fix[0]["file"], "crates/fractal_engine/src/render/coordinator.rs")
    self.assertEqual(len(outcome.needs_decision), 3)
    d_ws = next(item for item in outcome.needs_decision if item["file"] == "crates/fractal_server/src/main.rs")
    self.assertEqual(d_ws["line_start"], 42)
    self.assertEqual(d_ws["line_end"], 48)
    self.assertEqual(d_ws["symbol"], "serve_app")
    self.assertEqual(d_ws["related_files"], [])
    dec = next(item for item in outcome.needs_decision if item["file"] == "crates/fractal_server/src/render/renderer.rs")
    self.assertEqual(dec["line_start"], 1)
    self.assertEqual(dec["line_end"], 1)
    self.assertEqual(dec["symbol"], "")
    self.assertTrue(str(dec["recommendation"]).startswith("(Recommended) "))
    self.assertEqual(dec["related_files"], ["crates/fractal_engine/src/render.rs"])
    self.assertEqual(dec["promote_to"], "struct_or_skill_invariant")
    self.assertEqual(outcome.review_map["architectural_notes"], ["SafeImage remains sole pixel-dimension authority."])
