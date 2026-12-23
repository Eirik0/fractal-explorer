"""Unit tests for Pass-1 .cache/ persistence, Pass-2 tree resolution, and Stage-0 short-circuits."""

import json
from pathlib import Path
from typing import cast

from review_loop.digest import build_structural_digest
from review_loop.git_diff import collect_changes, is_valid_git_tree, run_git
from review_loop.pass1_cache import (
  PASS1_CACHE_PATH,
  maybe_short_circuit_round2,
  persist_pass1_cache,
  refresh_pass1_cache_after_arbiter,
  resolve_pass2_inputs,
)
from review_loop.testing.git_repo import git_commit_all, init_git_repo, run_git_command


def test_pass1_cache_round_trips_tree_sha_notes_and_short_circuits_non_logic_deltas(
  tmp_path: Path,
) -> None:
  repo, core_dir = _seed_feature_repo(tmp_path)
  full_bundle = collect_changes("main...", repo_root=repo)
  digest = build_structural_digest(full_bundle, repo_root=repo)
  meta = persist_pass1_cache(repo, full_bundle, digest)
  assert meta["branch"] == "cache-branch"
  assert is_valid_git_tree(repo, meta["pass1_tree_sha"])

  refresh_pass1_cache_after_arbiter(
    repo,
    {"prior_fixes": "", "pass1_cache_meta": meta},
    {
      "report": {
        "digest_snapshot": digest.snapshot.to_dict(),
        "review_map": {"architectural_notes": ["Keep Space pure."]},
      }
    },
  )

  same_result = resolve_pass2_inputs(
    full_bundle, prior_fixes="No edits yet.", prior_digest=None, repo_root=repo
  )
  assert same_result.exact_delta is True
  assert same_result.prior_snapshot is not None
  assert same_result.prior_snapshot["architectural_notes"] == ["Keep Space pure."]
  pass2_digest = build_structural_digest(
    full_bundle, repo_root=repo, prior_snapshot=same_result.prior_snapshot
  )
  empty_report = maybe_short_circuit_round2(
    same_result.review_bundle, pass2_digest, force_round2=False
  )
  assert empty_report is not None
  assert empty_report["skipped_reason"] == "empty_pass2_delta"
  assert cast("dict[str, object]", empty_report["review_map"])["architectural_notes"] == [
    "Keep Space pure."
  ]

  (repo / "README.md").write_text("# Docs\n", encoding="utf-8")
  dictionary_dir = repo / "tools" / "dictionaries"
  dictionary_dir.mkdir(parents=True)
  (dictionary_dir / "domain.txt").write_text("subpixel\n", encoding="utf-8")
  docs_result = resolve_pass2_inputs(
    collect_changes("main...", repo_root=repo),
    prior_fixes="Doc edits.",
    prior_digest=None,
    repo_root=repo,
  )
  assert docs_result.exact_delta is True
  doc_report = maybe_short_circuit_round2(
    docs_result.review_bundle, pass2_digest, force_round2=False, repo_root=repo
  )
  assert doc_report is not None
  assert doc_report["skipped_reason"] == "non_logic_pass2_delta"
  assert (
    maybe_short_circuit_round2(
      docs_result.review_bundle, pass2_digest, force_round2=True, repo_root=repo
    )
    is None
  )

  # Specialist-owned markdown (docs/proofs/** and .agents/**) never short-circuits.
  proofs_dir = repo / "docs" / "proofs"
  proofs_dir.mkdir(parents=True)
  (proofs_dir / "math_01.md").write_text("# Proof\n", encoding="utf-8")
  proof_result = resolve_pass2_inputs(
    collect_changes("main...", repo_root=repo),
    prior_fixes="Proof edit.",
    prior_digest=None,
    repo_root=repo,
  )
  assert (
    maybe_short_circuit_round2(
      proof_result.review_bundle, pass2_digest, force_round2=False, repo_root=repo
    )
    is None
  )

  (proofs_dir / "math_01.md").unlink()
  agents_dir = repo / ".agents" / "skills" / "review-loop"
  agents_dir.mkdir(parents=True)
  (agents_dir / "SKILL.md").write_text("# Skill\n", encoding="utf-8")
  skill_result = resolve_pass2_inputs(
    collect_changes("main...", repo_root=repo),
    prior_fixes="Skill edit.",
    prior_digest=None,
    repo_root=repo,
  )
  assert (
    maybe_short_circuit_round2(
      skill_result.review_bundle, pass2_digest, force_round2=False, repo_root=repo
    )
    is None
  )

  (agents_dir / "SKILL.md").unlink()
  (core_dir / "space_test.rs").write_text("#[test]\nfn ok() {}\n", encoding="utf-8")
  test_result = resolve_pass2_inputs(
    collect_changes("main...", repo_root=repo),
    prior_fixes="Added test.",
    prior_digest=None,
    repo_root=repo,
  )
  assert (
    maybe_short_circuit_round2(
      test_result.review_bundle, pass2_digest, force_round2=False, repo_root=repo
    )
    is None
  )


def test_pass1_cache_retains_multi_slot_baselines_and_never_short_circuits_agents_md(
  tmp_path: Path,
) -> None:
  repo, _ = _seed_feature_repo(tmp_path)
  full_bundle = collect_changes("main...", repo_root=repo)
  digest = build_structural_digest(full_bundle, repo_root=repo)
  meta = persist_pass1_cache(repo, full_bundle, digest)
  refresh_pass1_cache_after_arbiter(
    repo,
    {"prior_fixes": "", "pass1_cache_meta": meta},
    {
      "report": {
        "digest_snapshot": digest.snapshot.to_dict(),
        "review_map": {"architectural_notes": ["Keep Space pure."]},
      }
    },
  )

  # Intermediate base="HEAD" step cache write must never clobber the branch's main... baseline.
  head_bundle = collect_changes("HEAD", repo_root=repo)
  persist_pass1_cache(repo, head_bundle, build_structural_digest(head_bundle, repo_root=repo))

  (repo / "AGENTS.md").write_text("# Constitutional Rules\n", encoding="utf-8")
  agents_md_result = resolve_pass2_inputs(
    collect_changes("main...", repo_root=repo),
    prior_fixes="Updated AGENTS.md.",
    prior_digest=None,
    repo_root=repo,
  )
  assert agents_md_result.exact_delta is True
  assert agents_md_result.prior_snapshot is not None
  assert agents_md_result.prior_snapshot["architectural_notes"] == ["Keep Space pure."]
  assert (
    maybe_short_circuit_round2(
      agents_md_result.review_bundle, digest, force_round2=False, repo_root=repo
    )
    is None
  )


def test_pass1_cache_falls_back_on_corruption_or_branch_mismatch(tmp_path: Path) -> None:
  repo, _ = _seed_feature_repo(tmp_path)
  full_bundle = collect_changes("main...", repo_root=repo)
  digest = build_structural_digest(full_bundle, repo_root=repo)
  meta = persist_pass1_cache(repo, full_bundle, digest)

  cache_path = repo / PASS1_CACHE_PATH
  cache_path.write_text("{corrupt", encoding="utf-8")
  corrupt_result = resolve_pass2_inputs(
    full_bundle, prior_fixes="Retry.", prior_digest=None, repo_root=repo
  )
  assert corrupt_result.exact_delta is False
  assert corrupt_result.prior_snapshot is None

  base_rev = run_git(repo, "merge-base", "main", "HEAD").strip()
  cache_path.write_text(
    json.dumps(
      {
        "entries": [
          {
            "branch": "other-branch",
            "base_rev": base_rev,
            "pass1_tree_sha": meta["pass1_tree_sha"],
            "digest_snapshot": {},
          }
        ]
      }
    ),
    encoding="utf-8",
  )
  other_branch_result = resolve_pass2_inputs(
    full_bundle, prior_fixes="Retry.", prior_digest=None, repo_root=repo
  )
  assert other_branch_result.exact_delta is False
  assert other_branch_result.prior_snapshot is None


def _seed_feature_repo(tmp_path: Path) -> tuple[Path, Path]:
  repo = init_git_repo(tmp_path)
  core_dir = repo / "crates" / "app_core" / "src"
  core_dir.mkdir(parents=True)
  (core_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")
  run_git_command(repo, "switch", "-c", "cache-branch")
  (core_dir / "space.rs").write_text("pub struct Space;\npub fn step() {}\n", encoding="utf-8")
  git_commit_all(repo, "add step")
  return repo, core_dir
