"""Tests for Stage-1 Macro Critic scope resolution, trigger predicates, and prompt builder."""

import dataclasses
from pathlib import Path

import pytest

from review_loop.arbiter.arbitrate import (
  Stage1Candidates,
  build_arbiter_prompt,
  should_run_arbiter,
)
from review_loop.arbiter.macro import (
  build_macro_prompt,
  resolve_review_scope,
  should_run_macro_critic,
)
from review_loop.digest import DigestSnapshot, FileDelta, StructuralDigest
from review_loop.git_diff import DiffBundle


def _sample_digest(
  *, source_count: int = 1, pub_signatures: tuple[str, ...] = ()
) -> StructuralDigest:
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
    pub_signature_deltas=pub_signatures,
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
      source_count=1, pub_signatures=("+ crates/app_core/src/f0.rs :: pub fn image_size(&self)",)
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
  escalated_round_2_digest = dataclasses.replace(
    _sample_digest(source_count=4),
    pass2_delta_markdown="## Pass 1 -> Pass 2 Structural & Governance Delta\n- New export",
    pass2_macro_trigger=True,
  )
  assert should_run_macro_critic(
    small_bundle,
    escalated_round_2_digest,
    scope="holistic",
    prior_fixes="Refactored module surface in R1",
    repo_root=tmp_path,
  )
  assert not should_run_macro_critic(
    small_bundle,
    escalated_round_2_digest,
    scope="step",
    prior_fixes="Refactored module surface in R1",
    repo_root=tmp_path,
  )
  arbiter_round_2_prompt = build_arbiter_prompt(
    {},
    escalated_round_2_digest,
    user_goal="Verify Round 2 context",
    approved_decisions="- Chosen: Keep pure core",
    prior_fixes="Extracted helper module.",
  )
  assert "Round 2 Convergence Context" in arbiter_round_2_prompt
  assert "Extracted helper module." in arbiter_round_2_prompt
  assert "Pass 1 -> Pass 2 Structural & Governance Delta" in arbiter_round_2_prompt
  macro_round_2_prompt = build_macro_prompt(
    escalated_round_2_digest,
    user_goal="Verify Round 2 macro",
    approved_decisions="- Chosen: Keep pure core",
    prior_fixes="Extracted helper module.",
  )
  assert "Round 2 Convergence Context" in macro_round_2_prompt
  assert "Pass 1 -> Pass 2 Structural & Governance Delta" in macro_round_2_prompt
  assert "generated contract files" in macro_round_2_prompt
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
  decision_only = Stage1Candidates(
    auto_fix=[], needs_decision=[{"file": "a.rs"}], macro_challenges=[]
  )
  assert not should_run_arbiter(auto_only, macro_active=False)
  assert should_run_arbiter(auto_only, macro_active=True)
  assert should_run_arbiter(decision_only, macro_active=False)
  assert should_run_arbiter(decision_only, macro_active=True)
