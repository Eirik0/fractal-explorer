"""Tests for Stage-1 Macro Critic triggers and Stage-2 Chief-Architect Arbiter arbitration."""

import dataclasses
from pathlib import Path
from typing import cast

import pytest

import ask_guard
from review_loop.arbiter import (
  Stage1Candidates,
  apply_arbitration,
  build_arbiter_prompt,
  build_macro_prompt,
  index_stage1_candidates,
  resolve_review_scope,
  should_run_arbiter,
  should_run_macro_critic,
)
from review_loop.digest import DigestSnapshot, FileDelta, StructuralDigest
from review_loop.git_diff import DiffBundle
from single_axis import MAX_OPTION_CHARS, MAX_OPTION_LABEL_CHARS


def _sample_digest(*, source_count: int = 1, pub_sigs: tuple[str, ...] = ()) -> StructuralDigest:
  deltas = tuple(
    FileDelta(
      path=f"crates/app_core/src/f{i}.rs",
      label=f"crates/app_core/src/f{i}.rs",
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
    review_map={"reading_order": ["crates/app_core/src/f0.rs"], "architectural_notes": []},
    markdown="## Full-Branch Structural & Governance Digest",
  )


def _sample_options(*labels: str) -> list[dict[str, str]]:
  return [
    {
      "label": label,
      "mechanics": f"Apply {label} directly at the boundary.",
      "pros": "Preserves single-owner invariants cleanly.",
      "cons": "Adds explicit wiring at the call site.",
    }
    for label in labels
  ]


def test_scope_resolution_and_macro_trigger_predicates(tmp_path: Path) -> None:
  assert (
    resolve_review_scope(
      "", base_ref="HEAD", model="inherit", prior_fixes="", has_branch_commits=False
    )
    == "holistic"
  )
  assert (
    resolve_review_scope(
      "", base_ref="HEAD", model="flash", prior_fixes="", has_branch_commits=False
    )
    == "step"
  )
  assert (
    resolve_review_scope(
      "", base_ref="HEAD", model="inherit", prior_fixes="", has_branch_commits=True
    )
    == "step"
  )
  assert (
    resolve_review_scope(
      "", base_ref="origin/main...", model="inherit", prior_fixes="", has_branch_commits=True
    )
    == "holistic"
  )
  with pytest.raises(ValueError):
    resolve_review_scope(
      "invalid", base_ref="HEAD", model="inherit", prior_fixes="", has_branch_commits=False
    )

  small_bundle = DiffBundle(
    changed_files=["crates/app_core/src/f0.rs"],
    file_labels=["f0.rs"],
    inline_diff="x",
    omitted_files=[],
  )
  assert not should_run_macro_critic(
    small_bundle,
    _sample_digest(source_count=1),
    scope="holistic",
    prior_fixes="",
    repo_root=tmp_path,
  )
  assert should_run_macro_critic(
    small_bundle,
    _sample_digest(
      source_count=1, pub_sigs=("+ crates/app_core/src/f0.rs :: pub fn image_size(&self)",)
    ),
    scope="holistic",
    prior_fixes="",
    repo_root=tmp_path,
  )
  assert should_run_macro_critic(
    small_bundle,
    _sample_digest(source_count=4),
    scope="holistic",
    prior_fixes="",
    repo_root=tmp_path,
  )
  assert not should_run_macro_critic(
    small_bundle,
    _sample_digest(source_count=4),
    scope="holistic",
    prior_fixes="Fixed R1",
    repo_root=tmp_path,
  )
  escalated_r2_digest = dataclasses.replace(
    _sample_digest(source_count=4),
    pass2_delta_markdown="## Pass 1 -> Pass 2 Structural & Governance Delta\n- New export",
    pass2_macro_trigger=True,
  )
  assert should_run_macro_critic(
    small_bundle,
    escalated_r2_digest,
    scope="holistic",
    prior_fixes="Refactored module surface in R1",
    repo_root=tmp_path,
  )
  assert not should_run_macro_critic(
    small_bundle,
    escalated_r2_digest,
    scope="step",
    prior_fixes="Refactored module surface in R1",
    repo_root=tmp_path,
  )
  arb_r2_prompt = build_arbiter_prompt(
    {},
    escalated_r2_digest,
    user_goal="Verify Round 2 context",
    approved_decisions="- Chosen: Keep pure core",
    prior_fixes="Extracted helper module.",
  )
  assert "Round 2 Convergence Context" in arb_r2_prompt
  assert "Extracted helper module." in arb_r2_prompt
  assert "Pass 1 -> Pass 2 Structural & Governance Delta" in arb_r2_prompt
  macro_r2_prompt = build_macro_prompt(
    escalated_r2_digest,
    user_goal="Verify Round 2 macro",
    approved_decisions="- Chosen: Keep pure core",
    prior_fixes="Extracted helper module.",
  )
  assert "Round 2 Convergence Context" in macro_r2_prompt
  assert "Pass 1 -> Pass 2 Structural & Governance Delta" in macro_r2_prompt
  assert not should_run_macro_critic(
    small_bundle,
    _sample_digest(source_count=4),
    scope="step",
    prior_fixes="",
    repo_root=tmp_path,
  )

  vite_digest = StructuralDigest(
    file_deltas=(FileDelta("web-ui/vite.config.ts", "vite.config.ts", "prod", 2, 1, 30, 31),),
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
  assert should_run_macro_critic(
    small_bundle, vite_digest, scope="holistic", prior_fixes="", repo_root=tmp_path
  )

  (tmp_path / "project.toml").write_text(
    '[review]\nstructural_triggers = ["crates/app_state/**"]\n', encoding="utf-8"
  )
  state_digest = dataclasses.replace(
    vite_digest,
    file_deltas=(FileDelta("crates/app_state/src/wire.rs", "wire.rs", "prod", 1, 0, 10, 11),),
  )
  assert should_run_macro_critic(
    small_bundle, state_digest, scope="holistic", prior_fixes="", repo_root=tmp_path
  )

  auto_only = Stage1Candidates(auto_fix=[{"file": "a.rs"}], needs_decision=[], macro_challenges=[])
  dec_only = Stage1Candidates(auto_fix=[], needs_decision=[{"file": "a.rs"}], macro_challenges=[])
  assert not should_run_arbiter(auto_only, macro_active=False)
  assert should_run_arbiter(auto_only, macro_active=True)
  assert should_run_arbiter(dec_only, macro_active=False)
  assert should_run_arbiter(dec_only, macro_active=True)


def test_arbiter_vetoes_local_dry_regressions_projects_unified_options_and_caps_decisions() -> None:
  digest = _sample_digest(source_count=2)
  macro_prompt = build_macro_prompt(
    digest, user_goal="Coalesce resize bursts", approved_decisions="- Keep single dimension owner"
  )
  assert "Never call `run_command`" in macro_prompt
  assert "checklist.md\n" not in macro_prompt
  assert "for this repository." in macro_prompt

  stage1 = Stage1Candidates(
    auto_fix=[
      {
        "disposition": "auto_fix",
        "severity": "medium",
        "file": "crates/app_core/src/cartesian_space.rs",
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
        "file": "crates/app_engine/src/render/coordinator.rs",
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
        "file": "crates/app_server/src/main.rs",
        "line_start": 42,
        "line_end": 48,
        "symbol": "serve_app",
        "title": "Tighten upgrade limit",
        "reachability": "WS upgrade",
        "why": "Bound payload",
        "recommendation": "Cap at 64 KiB.",
        "reviewers": ["Lens [systems-concurrency-math]"],
      },
      {
        "disposition": "needs_decision",
        "severity": "medium",
        "file": "crates/app_server/src/server/auth.rs",
        "line_start": 12,
        "line_end": 18,
        "symbol": "redact_debug",
        "title": "Dominated token redaction fix",
        "reachability": "Debug impl",
        "why": "AGENTS.md mandates redacted Debug tokens",
        "recommendation": "Write <redacted> in fmt::Debug.",
        "reviewers": ["Lens [idioms-tests-docs]"],
      },
    ],
    macro_challenges=[
      {
        "severity": "high",
        "scope": [
          "crates/app_server/src/render/renderer.rs",
          "crates/app_engine/src/render.rs",
        ],
        "title": "Work-stealing scheduler stranded in app_server ahead of Phase 3 Wasm",
        "invariant_or_phase_collision": "Blocks Phase 3 app_wasm reuse",
        "recommendation": "Duplicate scheduler in app_wasm",
        "alternatives": ["Extract RenderCoordinator into shared engine crate"],
      }
    ],
  )
  arb_prompt = build_arbiter_prompt(
    index_stage1_candidates(stage1), digest, user_goal="Split crates", approved_decisions=""
  )
  assert '"A1"' in arb_prompt
  assert '"M1"' in arb_prompt
  assert "for this repository." in arb_prompt

  arbiter_output: dict[str, object] = {
    "vetoed_ids": ["A1", "INVENTED_99"],
    "promoted_auto_fixes": [
      {
        "source_id": "D2",
        "file": "crates/app_server/src/server/auth.rs",
        "fix": "Redact token fields in fmt::Debug per AGENTS.md §4.",
      },
      {
        "source_id": "A1",
        "file": "crates/app_core/src/cartesian_space.rs",
        "fix": "Vetoed A* item must never re-enter via promoted_auto_fixes.",
      },
    ],
    "decisions": [
      {
        "source_ids": ["D1"],
        "depends_on": [0, 1, 2, 9],
        "resolution_mode": "single_axis_commit",
        "severity": "medium",
        "file": "crates/app_server/src/main.rs:42",
        "related_files": ["crates/app_server/src/main.rs:48"],
        "title": "Preserve WS upgrade bound",
        "question": "Which WebSocket upgrade frame ceiling should app_server enforce?",
        "invariant_or_reachability": "WS boundary",
        "why": "Single boundary validation.",
        "specimen": "WebSocketUpgrade::max_frame_size(64 * 1024)",
        "options": _sample_options(
          "(Recommended) Recommended: Cap WS frame size.",
          "Keep default",
          "Cap at 256 KiB",
          "Cap at 1 MiB",
          "Extra 5th trimmed",
        ),
        "recommendation_sacrifice": "Rejects legitimate JSON messages above 64 KiB.",
        "promote_to": "S0_test_or_lint",
      },
      {
        "source_ids": ["M1", "D1"],
        "depends_on": [1],
        "resolution_mode": "single_axis_commit",
        "severity": "high",
        "file": "crates/app_server/src/render/renderer.rs",
        "related_files": ["crates/app_engine/src/render.rs"],
        "title": "Extract runtime-agnostic RenderCoordinator into app_engine",
        "question": "Where should the runtime-agnostic RenderCoordinator state machine live?",
        "invariant_or_reachability": "Phase 3 app_wasm requires shared work-stealing scheduler",
        "why": "Leaving work-stealing in app_server forces Wasm duplication.",
        "specimen": "crates/app_engine/src/render/coordinator.rs :: pub struct RenderCoordinator",
        "options": _sample_options(
          "Extract RenderCoordinator into app_engine.",
          "Defer extraction until Phase 3",
        ),
        "recommendation_sacrifice": "Moves scheduler module across crates in this PR.",
        "promote_to": "struct_or_skill_invariant",
      },
      {
        "source_ids": ["M1"],
        "depends_on": [1, 2],
        "resolution_mode": "open_frame",
        "severity": "low",
        "file": "crates/app_core/src/a.rs",
        "title": "Third decision kept",
        "question": "",
        "invariant_or_reachability": "Core",
        "why": "Valid",
        "specimen": "pub struct Tile;",
        "options": _sample_options("Do third.", "Skip third"),
        "recommendation_sacrifice": "Requires upfront schema alignment.",
        "promote_to": "none",
      },
      {
        "source_ids": ["A2"],
        "depends_on": [],
        "resolution_mode": "single_axis_commit",
        "severity": "low",
        "file": "crates/app_engine/src/render/coordinator.rs",
        "title": "Fourth low-severity decision truncated past cap",
        "question": "Should fourth decision run?",
        "invariant_or_reachability": "Drain",
        "why": "Truncated",
        "specimen": "fn drain()",
        "options": _sample_options("Should not drop A2 from auto_fix.", "Keep A2"),
        "recommendation_sacrifice": "None",
        "promote_to": "none",
      },
      {
        "source_ids": ["HALLUCINATED_ID"],
        "depends_on": [],
        "resolution_mode": "single_axis_commit",
        "severity": "high",
        "file": "fake.rs",
        "title": "Hallucinated finding must be dropped",
        "question": "Should hallucinated finding run?",
        "invariant_or_reachability": "None",
        "why": "Ungrounded",
        "specimen": "",
        "options": _sample_options("Ignore", "Keep"),
        "recommendation_sacrifice": "None",
        "promote_to": "none",
      },
    ],
    "architectural_notes": ["Single owner remains sole pixel-dimension authority."],
  }

  outcome = apply_arbitration(stage1, arbiter_output, base_review_map=digest.review_map)
  assert outcome.vetoed_count == 1
  assert len(outcome.auto_fix) == 2
  assert outcome.auto_fix[0]["file"] == "crates/app_engine/src/render/coordinator.rs"
  assert outcome.auto_fix[1]["file"] == "crates/app_server/src/server/auth.rs"
  assert outcome.auto_fix[1]["line_start"] == 12
  assert outcome.auto_fix[1]["symbol"] == "redact_debug"
  assert len(outcome.needs_decision) == 3

  d_ws = outcome.needs_decision[0]
  assert d_ws["depends_on"] == []
  assert d_ws["resolution_mode"] == "single_axis_commit"
  assert d_ws["recommendation"] == "(Recommended) Cap WS frame size."
  assert d_ws["line_start"] == 42
  assert d_ws["line_end"] == 48
  assert d_ws["symbol"] == "serve_app"
  assert d_ws["related_files"] == []
  assert len(cast("list[str]", d_ws["alternatives"])) == 3
  tradeoffs_out = cast("list[dict[str, str]]", d_ws["option_tradeoffs"])
  assert len(tradeoffs_out) == 4
  assert tradeoffs_out[0]["option"] == "(Recommended) Cap WS frame size."
  assert d_ws["recommendation_sacrifice"] == "Rejects legitimate JSON messages above 64 KiB."

  dec = outcome.needs_decision[1]
  assert dec["depends_on"] == [1]
  assert dec["resolution_mode"] == "single_axis_commit"
  assert str(dec["recommendation"]).startswith("(Recommended) ")
  assert dec["alternatives"] == ["Defer extraction until Phase 3"]
  assert dec["related_files"] == ["crates/app_engine/src/render.rs"]
  assert dec["promote_to"] == "struct_or_skill_invariant"

  assert outcome.needs_decision[2]["depends_on"] == [1, 2]
  assert outcome.needs_decision[2]["resolution_mode"] == "open_frame"
  assert outcome.needs_decision[2]["question"] == "Third decision kept?"
  assert outcome.review_map["architectural_notes"] == [
    "Single owner remains sole pixel-dimension authority."
  ]


def test_bundled_or_incomplete_decisions_downgrade_to_open_frame() -> None:
  digest = _sample_digest(source_count=2)
  stage1 = Stage1Candidates(
    auto_fix=[],
    needs_decision=[
      {
        "disposition": "needs_decision",
        "severity": "medium",
        "file": "crates/app_core/src/a.rs",
        "line_start": 1,
        "line_end": 4,
        "symbol": "alpha",
        "title": "Root alpha design",
        "reachability": "Alpha call",
        "why": "Trade-off",
        "recommendation": "Use alpha struct",
        "alternatives": ["Fallback stage1 alternative"],
      },
      {
        "disposition": "needs_decision",
        "severity": "high",
        "file": "crates/app_core/src/b.rs",
        "line_start": 5,
        "line_end": 9,
        "symbol": "beta",
        "title": "Child beta design",
        "reachability": "Beta call",
        "why": "Depends on alpha",
        "recommendation": "Use beta slice",
        "alternatives": ["Keep beta vec"],
      },
      {
        "disposition": "needs_decision",
        "severity": "medium",
        "file": "crates/app_core/src/c.rs",
        "line_start": 1,
        "line_end": 3,
        "symbol": "gamma",
        "title": "Incomplete trade-off matrix",
        "reachability": "Gamma call",
        "why": "Missing downside on alternative",
        "recommendation": "Use gamma enum",
        "alternatives": ["Use gamma flags"],
      },
    ],
    macro_challenges=[],
  )
  adversarial_arbiter: dict[str, object] = {
    "vetoed_ids": [],
    "promoted_auto_fixes": [],
    "decisions": [
      {
        "source_ids": ["UNGROUNDED_RAW_1"],
        "depends_on": [],
        "resolution_mode": "single_axis_commit",
        "severity": "high",
        "file": "crates/app_core/src/dropped.rs",
        "title": "Dropped raw index 1",
        "question": "Should dropped item run?",
        "invariant_or_reachability": "None",
        "why": "Dropped",
        "specimen": "fn dropped()",
        "options": _sample_options("Drop", "Keep"),
        "recommendation_sacrifice": "None",
        "promote_to": "none",
      },
      {
        "source_ids": ["D1"],
        "depends_on": [1],
        "resolution_mode": "single_axis_commit",
        "severity": "medium",
        "file": "crates/app_core/src/a.rs",
        "title": "Root alpha design",
        "question": (
          "How should (1) alpha and (2) layout work? And should we migrate beta right now?"
        ),
        "invariant_or_reachability": "Alpha",
        "why": "Bundled question + Stage-1 fallback must downgrade to open_frame",
        "specimen": "pub struct Alpha;",
        "options": [
          {
            "label": "(Recommended: fast) Use alpha struct\nwith newline",
            "mechanics": "Struct wrapper.",
            "pros": "Type-safe.",
            "cons": "Extra import.",
          },
          {
            "label": "(Recommended) Use alpha struct with newline",
            "mechanics": "Duplicate.",
            "pros": "Same.",
            "cons": "Same.",
          },
          {
            "label": "Other: ask user",
            "mechanics": "Manual other.",
            "pros": "None.",
            "cons": "Invalid.",
          },
        ],
        "recommendation_sacrifice": "Introduces an explicit wrapper struct.",
        "promote_to": "none",
      },
      {
        "source_ids": ["D2"],
        "depends_on": [2],
        "resolution_mode": "single_axis_commit",
        "severity": "high",
        "file": "crates/app_core/src/b.rs",
        "title": "Child beta",
        "question": (
          "How should (Phase 1) framing and (Phase 2) part 10 headers separate (Axis A) from "
          "(Axis B)?"
        ),
        "invariant_or_reachability": "Beta",
        "why": "Child of raw index 2 (remapped to output 1)",
        "specimen": "pub fn beta(slice: &[u32])",
        "options": _sample_options("Use beta slice", "Keep beta vec"),
        "recommendation_sacrifice": "Borrows caller slice lifetime.",
        "promote_to": "none",
      },
      {
        "source_ids": ["D3"],
        "depends_on": [],
        "resolution_mode": "single_axis_commit",
        "severity": "medium",
        "file": "crates/app_core/src/c.rs",
        "title": "Incomplete trade-off matrix",
        "question": "Which representation should gamma use?",
        "invariant_or_reachability": "Gamma",
        "why": "Missing cons on alternative must downgrade to open_frame",
        "specimen": "pub enum Gamma {}",
        "options": [
          {
            "label": "Use gamma enum",
            "mechanics": "Closed Rust enum.",
            "pros": "Exhaustive match.",
            "cons": "Requires match arm per variant.",
          },
          {
            "label": "Use gamma flags",
            "mechanics": "Bitflags wrapper.",
            "pros": "Compact bitmask.",
            "cons": "",
          },
        ],
        "recommendation_sacrifice": "Requires match arm per variant.",
        "promote_to": "none",
      },
    ],
    "architectural_notes": [],
  }
  outcome = apply_arbitration(stage1, adversarial_arbiter, base_review_map=digest.review_map)
  assert len(outcome.needs_decision) == 3

  bundled_root = outcome.needs_decision[0]
  assert bundled_root["depends_on"] == []
  assert bundled_root["resolution_mode"] == "open_frame"
  assert "(1)" in str(bundled_root["question"])
  assert bundled_root["alternatives"] == ["Fallback stage1 alternative"]
  raw_bundled_verdict = ask_guard.evaluate_questions(
    [
      {
        "question": bundled_root["question"],
        "options": [
          bundled_root["recommendation"],
          *cast("list[str]", bundled_root["alternatives"]),
        ],
        "is_multi_select": False,
      }
    ]
  )
  assert raw_bundled_verdict.decision == "deny"

  clean_child = outcome.needs_decision[1]
  assert clean_child["depends_on"] == [1]
  assert clean_child["resolution_mode"] == "single_axis_commit"
  clean_verdict = ask_guard.evaluate_questions(
    [
      {
        "question": clean_child["question"],
        "options": [clean_child["recommendation"], *cast("list[str]", clean_child["alternatives"])],
        "is_multi_select": False,
      }
    ]
  )
  assert clean_verdict.decision == "allow", f"Bilateral parity failed: {clean_verdict.reason}"

  incomplete_tradeoff = outcome.needs_decision[2]
  assert incomplete_tradeoff["resolution_mode"] == "open_frame"


def test_unclosed_recommended_tags_multiline_files_and_label_bounds_keep_parity() -> None:
  stage1 = Stage1Candidates(
    auto_fix=[],
    needs_decision=[
      {
        "disposition": "needs_decision",
        "severity": "medium",
        "file": "crates/app_core/src/a.rs",
        "line_start": 1,
        "line_end": 2,
        "symbol": "f",
        "title": "Edge parity",
        "reachability": "Reachable",
        "why": "Parity",
        "recommendation": "Use arena",
        "alternatives": ["Keep flat vector"],
      }
    ],
    macro_challenges=[],
  )
  exact_max_label = "x" * MAX_OPTION_LABEL_CHARS
  over_max_label = "y" * (MAX_OPTION_LABEL_CHARS + 1)
  payload: dict[str, object] = {
    "vetoed_ids": [],
    "promoted_auto_fixes": [],
    "decisions": [
      {
        "source_ids": ["D1"],
        "depends_on": [],
        "resolution_mode": "single_axis_commit",
        "severity": "medium",
        "file": "crates/app_core/src/a.rs",
        "title": "Unclosed alternative tag",
        "question": "Which approach should this module use?",
        "invariant_or_reachability": "Reachable",
        "why": "Unclosed (Recommended prefix on alternative",
        "specimen": "fn f() {}",
        "options": _sample_options(
          "Use arena allocator",
          "(Recommended \u2014 keep flat vector (fast path)",
        ),
        "recommendation_sacrifice": "Extra indirection.",
        "promote_to": "none",
      },
      {
        "source_ids": ["D1"],
        "depends_on": [],
        "resolution_mode": "single_axis_commit",
        "severity": "medium",
        "file": "crates/app_core/\nsrc/a.rs",
        "title": "Short fallback question with exact 226-char label",
        "question": "   Why?      ",
        "invariant_or_reachability": "Reachable",
        "why": "Multi-line file key + exact schema max label",
        "specimen": "fn f() {}",
        "options": _sample_options(exact_max_label, "Keep flat vector"),
        "recommendation_sacrifice": "Long option label.",
        "promote_to": "none",
      },
      {
        "source_ids": ["D1"],
        "depends_on": [],
        "resolution_mode": "single_axis_commit",
        "severity": "medium",
        "file": "crates/app_core/src/a.rs",
        "title": "227-char unprefixed label exceeds post-prefix 240-char cap",
        "question": "Which approach should this module use?",
        "invariant_or_reachability": "Reachable",
        "why": "227 + 14 == 241 > 240",
        "specimen": "fn f() {}",
        "options": _sample_options(over_max_label, "Keep flat vector"),
        "recommendation_sacrifice": "Too long after prefix.",
        "promote_to": "none",
      },
    ],
    "architectural_notes": [],
  }
  outcome = apply_arbitration(stage1, payload, base_review_map={})
  assert len(outcome.needs_decision) == 3

  unclosed_alt = outcome.needs_decision[0]
  assert unclosed_alt["alternatives"] == ["(Recommended \u2014 keep flat vector (fast path)"]
  assert unclosed_alt["resolution_mode"] == "open_frame"

  exact_bound = outcome.needs_decision[1]
  assert "\n" not in str(exact_bound["question"])
  assert len(str(exact_bound["recommendation"])) == MAX_OPTION_CHARS
  assert exact_bound["resolution_mode"] == "single_axis_commit"
  verdict = ask_guard.evaluate_questions(
    [
      {
        "question": exact_bound["question"],
        "options": [exact_bound["recommendation"], *cast("list[str]", exact_bound["alternatives"])],
        "is_multi_select": False,
      }
    ]
  )
  assert verdict.decision == "allow", verdict.reason

  over_bound = outcome.needs_decision[2]
  assert over_bound["resolution_mode"] == "open_frame"
