"""Tests for Stage-0 zero-truncation structural digest, peer constants, review_map, and Pass-2 snapshot diffs."""

import unittest
from pathlib import Path
from typing import cast

from review_loop.digest import DigestSnapshot, build_structural_digest, compute_pass2_delta
from review_loop.git_diff import MAX_INLINE_DIFF_CHARS, collect_changes
from review_loop.git_test_support import git_commit_all, run_git_cmd, temp_git_repo


def _seed_digest_repo(repo: Path) -> None:
  (repo / "ROADMAP.md").write_text(
    "# Roadmap\n\n## Phase 2 — Workspace Split\n### Phase 2a — Done\n- [x] Done item\n  indented detail\n\n"
    "### Phase 2b — Active\n- [ ] Split UI\n\n## Phase 3 — Wasm PWA\n- [ ] Ship Wasm\n",
    encoding="utf-8",
  )
  wf_dir = repo / ".github" / "workflows"
  wf_dir.mkdir(parents=True)
  (wf_dir / "ci.yaml").write_text("name: CI\non:\n  pull_request:\n  workflow_dispatch:\n", encoding="utf-8")
  (wf_dir / "release.yaml").write_text(
    "name: Release\non:\n  push:\njobs:\n  b:\n    steps:\n      - run: cargo build --release\n",
    encoding="utf-8",
  )
  wire_dir = repo / "crates" / "fractal_state" / "src"
  wire_dir.mkdir(parents=True)
  (wire_dir / "wire.rs").write_text("pub const MAX_COLOR_STEPS: u32 = 4096;\n", encoding="utf-8")
  ui_set = repo / "fractal-explorer-ui" / "src" / "settings"
  ui_set.mkdir(parents=True)
  (ui_set / "color.settings.ts").write_text("const MAX_COLOR_STEPS = 1000;\n", encoding="utf-8")
  for idx in range(6):
    base_body = "\n".join(f"pub fn keep_{idx}_{j}() -> u32 {{ {j} }}" for j in range(16))
    (repo / f"m{idx}.rs").write_text(f"{base_body}\n", encoding="utf-8")
  git_commit_all(repo, "initial")

  run_git_cmd(repo, "switch", "-c", "feature-branch")
  sub = repo / "crates" / "fractal_core" / "src"
  sub.mkdir(parents=True)
  for idx in range(6):
    run_git_cmd(repo, "mv", f"m{idx}.rs", f"crates/fractal_core/src/m{idx}.rs")
    base_body = "\n".join(f"pub fn keep_{idx}_{j}() -> u32 {{ {j} }}" for j in range(16))
    extra = "\n".join(f"pub fn extra_{idx}_{k}(&mut self) {{}}" for k in range(10))
    (sub / f"m{idx}.rs").write_text(
      f'#[expect(clippy::suboptimal_flops, reason = "ok")]\n{base_body}\n{extra}\n',
      encoding="utf-8",
    )
  git_commit_all(repo, "Move and mutate files in one impure commit")

  (wire_dir / "wire.rs").write_text(
    "use fractal_core::Point;\npub const MAX_COLOR_STEPS: u32 = 4096;\npub fn parse(cb: impl FnMut() -> bool) {}\n",
    encoding="utf-8",
  )
  (repo / "AGENTS.md").write_text("Mention #[expect(foo)] and oxlint-disable in prose only.\n", encoding="utf-8")
  (repo / "tool_api.py").write_text(
    '"""Docstring example with fake pragma: run()  # noqa: S603"""\n'
    "# Retire legacy noqa comments from prose without triggering suppression counts.\n"
    'import pathlib\nfrom tools import core\nCHECKLIST_PATH: str = ".agents/skills/checklist.md"  # trailing comment\n'
    "MIN_RETRY_OFFSET = -5\n"
    'FAKE_TOKEN = "#[expect(not_rust)"\n'
    "class PublicModel:\n  def build(\n    self,\n    count: int,\n  ) -> str:\n    return str(count)\n"
    "class _PrivateHelper:\n  def hidden(self) -> None:\n    return None\n"
    "def run_check(\n  target: str,\n) -> bool:\n  return bool(target)  # noqa: S603, S607\n"
    "def suppressed() -> int:\n  return 1  # type: ignore[return-value]\n",
    encoding="utf-8",
  )
  helper_dir = repo / "scripts" / "tests"
  helper_dir.mkdir(parents=True)
  (helper_dir / "git_helpers.py").write_text("def make_repo() -> None:\n  return None\n", encoding="utf-8")
  big_test_body = "\n".join(["def test_case() -> None:\n  assert True"] * 120) + "\n#" + ("x" * MAX_INLINE_DIFF_CHARS)
  (repo / "tools_ci_test.py").write_text(f"from tools import helper\n{big_test_body}\n", encoding="utf-8")
  (wf_dir / "ci.yaml").write_text("name: CI\non:\n  pull_request:\n", encoding="utf-8")
  git_commit_all(repo, "Update wire, workflows, and large test")


class TestDigest(unittest.TestCase):
  def test_digest_covers_omitted_files_peer_constants_workflows_seams_and_scoped_governance(self) -> None:
    with temp_git_repo() as repo:
      _seed_digest_repo(repo)

      bundle = collect_changes("main...", repo_root=repo)
      self.assertIn("tools_ci_test.py", bundle.omitted_files)
      digest = build_structural_digest(bundle, repo_root=repo)

      self.assertIn("tools_ci_test.py", digest.omitted_summaries)
      self.assertIn("test", digest.omitted_summaries["tools_ci_test.py"])
      self.assertTrue(any(row.mixed_move_and_edit for row in digest.commit_seams))
      self.assertTrue(any("[&mut self]" in sig for sig in digest.pub_signature_deltas))
      self.assertTrue(any("[callback]" in sig for sig in digest.pub_signature_deltas))
      self.assertTrue(any("MAX_COLOR_STEPS = 4096" in c for c in digest.peer_constants))
      self.assertTrue(any("MAX_COLOR_STEPS = 1000" in c for c in digest.peer_constants))
      self.assertTrue(any("release.yaml: on=[push] [runs --release build]" in w for w in digest.workflow_triggers))
      self.assertEqual(digest.governance_delta.get("rust_expect"), 6)
      self.assertEqual(digest.governance_delta.get("python_noqa_subprocess"), 1)
      self.assertEqual(digest.governance_delta.get("python_suppressions"), 1)
      self.assertIn("## Phase 2", digest.roadmap_horizon)
      self.assertIn("### Phase 2b", digest.roadmap_horizon)
      self.assertNotIn("Phase 2a", digest.roadmap_horizon)
      self.assertIn("## Phase 3", digest.roadmap_horizon)
      self.assertTrue(any("def PublicModel.build(" in s for s in digest.pub_signature_deltas))
      self.assertTrue(any("def run_check(target: str) -> bool" in s for s in digest.pub_signature_deltas))
      self.assertFalse(any("hidden" in s for s in digest.pub_signature_deltas))
      self.assertFalse(any("make_repo" in s for s in digest.pub_signature_deltas))
      self.assertTrue(digest.pub_signature_deltas[0].startswith("+ crates/fractal_core/"))
      self.assertTrue(any("CHECKLIST_PATH = '.agents/skills/checklist.md'" in c for c in digest.peer_constants))
      self.assertTrue(any("MIN_RETRY_OFFSET = -5" in c for c in digest.peer_constants))
      self.assertTrue(digest.import_edges[0].startswith("[prod] crates/"))

      reading_order = cast("list[str]", digest.review_map["reading_order"])
      self.assertTrue(reading_order[0].startswith("crates/fractal_core/"))
      self.assertTrue(reading_order[-1].startswith("tools_ci_test.py"))

  def test_pass2_snapshot_delta_detects_new_public_signatures_and_suppressions(self) -> None:
    prior = DigestSnapshot(
      base_rev="a" * 40,
      pub_signatures=("crates/fractal_core/src/a.rs :: pub fn existing()",),
      suppressions={"rust_expect": 1, "dictionary_entries": -2},
      cross_module_imports=("[prod] crates/fractal_engine/src/x.rs -> use fractal_core::Point",),
    )
    current = DigestSnapshot(
      base_rev="a" * 40,
      pub_signatures=(
        "crates/fractal_core/src/a.rs :: pub fn existing()",
        "crates/fractal_core/src/cartesian_space.rs :: pub const fn image_size(&self)",
      ),
      suppressions={"rust_expect": 2},
      cross_module_imports=(
        "[prod] crates/fractal_engine/src/x.rs -> use fractal_core::Point",
        "[test] crates/fractal_engine/src/mandelbrot.rs -> use super::julia::Julia",
      ),
    )
    delta_md = compute_pass2_delta(current, prior)
    self.assertIn("image_size(&self)", delta_md)
    self.assertIn("`rust_expect`: `+1`", delta_md)
    self.assertIn("`dictionary_entries`: `+2`", delta_md)
    self.assertIn("use super::julia::Julia", delta_md)
    self.assertEqual(compute_pass2_delta(prior, prior), "")

    mismatched_head = DigestSnapshot(
      base_rev="b" * 40,
      pub_signatures=("crates/fractal_core/src/new.rs :: pub fn incremental()",),
      suppressions={"rust_expect": 1},
    )
    self.assertEqual(compute_pass2_delta(mismatched_head, prior, incremental_head=False), "")
    inc_md = compute_pass2_delta(mismatched_head, prior, incremental_head=True)
    self.assertIn("incremental()", inc_md)
    self.assertIn("`rust_expect`: `+1`", inc_md)

  def test_committed_range_reads_target_revision_loc_instead_of_dirty_worktree(self) -> None:
    with temp_git_repo() as repo:
      (repo / "mod.rs").write_text("pub fn a() {}\n", encoding="utf-8")
      git_commit_all(repo, "c1")
      (repo / "mod.rs").write_text("pub fn a() {}\npub fn b() {}\npub fn c() {}\n", encoding="utf-8")
      git_commit_all(repo, "c2")
      (repo / "mod.rs").write_text("\n".join(f"pub fn f{i}() {{}}" for i in range(25)) + "\n", encoding="utf-8")
      git_commit_all(repo, "c3")

      bundle = collect_changes("HEAD~2..HEAD~1", repo_root=repo)
      digest = build_structural_digest(
        bundle,
        repo_root=repo,
        prior_snapshot={"base_rev": bundle.base_rev, "architectural_notes": ["Keep SafeImage size authority."]},
      )
      self.assertEqual(digest.file_deltas[0].after_loc, 3)
      self.assertEqual(digest.snapshot.architectural_notes, ("Keep SafeImage size authority.",))
      self.assertEqual(digest.review_map["architectural_notes"], ["Keep SafeImage size authority."])
      round_tripped = DigestSnapshot.from_mapping(digest.snapshot.to_dict())
      self.assertEqual(round_tripped.architectural_notes, ("Keep SafeImage size authority.",))
