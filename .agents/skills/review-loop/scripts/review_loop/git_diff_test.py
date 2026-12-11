"""Tests for git diff collection, NUL status parsing, and inline budget packing."""

from pathlib import Path

import pytest

from review_loop.git_diff import MAX_INLINE_DIFF_CHARS, collect_changes, resolve_base
from review_loop.git_test_support import git_commit_all, init_git_repo, run_git_cmd


def test_collect_changes_handles_renames_spaces_lockfiles_and_untracked(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  run_git_cmd(repo, "config", "diff.mnemonicPrefix", "true")

  original = (
    "pub fn alpha() -> u32 {\n  let x = 10;\n  let y = 20;\n  let z = 30;\n  x + y + z\n}\n"
  )
  updated = "pub fn alpha() -> u32 {\n  let x = 10;\n  let y = 20;\n  let z = 31;\n  x + y + z\n}\n"
  (repo / "old name.rs").write_bytes(original.encode("utf-8"))
  (repo / "name.rs").write_text("pub fn root_name() {}\n", encoding="utf-8")
  (repo / "Cargo.lock").write_bytes(b"lock-v1\n")
  (repo / "uv.lock").write_bytes(b"uv-v1\n")
  git_commit_all(repo, "initial")

  (repo / "new b").mkdir()
  run_git_cmd(repo, "mv", "old name.rs", "new b/name.rs")
  (repo / "new b/name.rs").write_bytes(updated.encode("utf-8"))
  (repo / "name.rs").write_text("pub fn root_name() { let _ = 1; }\n", encoding="utf-8")
  (repo / "Cargo.lock").write_bytes(b"lock-v2\n")
  (repo / "uv.lock").write_bytes(b"uv-v2\n")
  (repo / "mise.lock").write_bytes(b"mise-v1\n")
  (repo / "empty.txt").write_bytes(b"")
  (repo / "binary.bin").write_bytes(b"\x00\x01\x02")
  (repo / "large.rs").write_text("x" * (MAX_INLINE_DIFF_CHARS + 500), encoding="utf-8")

  bundle = collect_changes("HEAD", repo_root=repo)

  assert "new b/name.rs" in bundle.changed_files
  assert "name.rs" in bundle.changed_files
  assert "empty.txt" in bundle.changed_files
  assert "binary.bin" in bundle.changed_files
  assert "large.rs" in bundle.omitted_files
  assert "Cargo.lock" not in bundle.inline_diff
  assert "uv.lock" not in bundle.inline_diff
  assert "mise.lock" not in bundle.inline_diff
  assert "b/new b/name.rs" in bundle.inline_diff
  assert any("renamed from old name.rs" in label for label in bundle.file_labels)


def test_merge_base_worktree_mode_isolates_upstream_bumps_and_includes_dirty_fixes(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "Cargo.toml").write_text('[package]\nversion = "0.1.0"\n', encoding="utf-8")
  (repo / "lib.rs").write_text("pub fn v0() {}\n", encoding="utf-8")
  git_commit_all(repo, "Initial main")

  run_git_cmd(repo, "switch", "-c", "add-feature")
  (repo / "lib.rs").write_text("pub fn step1() {}\n", encoding="utf-8")
  git_commit_all(repo, "Add step one")
  (repo / "step2.rs").write_text("pub fn step2() {}\n", encoding="utf-8")
  git_commit_all(repo, "Add step two")

  run_git_cmd(repo, "switch", "main")
  (repo / "Cargo.toml").write_text('[package]\nversion = "0.2.0"\n', encoding="utf-8")
  (repo / "upstream.rs").write_text("pub fn upstream_only() {}\n", encoding="utf-8")
  git_commit_all(repo, "Bump version to 0.2.0 in CI")

  run_git_cmd(repo, "switch", "add-feature")
  (repo / "lib.rs").write_text("pub fn step1_refined() {}\n", encoding="utf-8")
  (repo / "round1_test.rs").write_text("pub fn added_in_round1() {}\n", encoding="utf-8")

  bundle = collect_changes("main...", repo_root=repo)

  assert set(bundle.changed_files) == {"lib.rs", "step2.rs", "round1_test.rs"}
  assert bundle.targets_worktree
  assert "Cargo.toml" not in bundle.changed_files
  assert "upstream.rs" not in bundle.changed_files
  assert "step1_refined" in bundle.inline_diff
  assert "added_in_round1" in bundle.inline_diff
  assert len(bundle.commit_subjects) == 2

  committed_branch = collect_changes("main...add-feature", repo_root=repo)
  assert not committed_branch.targets_worktree
  assert set(committed_branch.changed_files) == {"lib.rs", "step2.rs"}
  assert "step1_refined" not in committed_branch.inline_diff

  tip_commit = collect_changes("HEAD~1..HEAD", repo_root=repo)
  assert not tip_commit.targets_worktree
  assert tip_commit.changed_files == ["step2.rs"]


def test_resolve_base_rejects_flag_injection_degenerate_ranges_and_unknown_revs(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "seed.txt").write_text("ok\n", encoding="utf-8")
  git_commit_all(repo, "seed")

  for invalid in (
    "",
    "--output=evil",
    "HEAD~99",
    "..",
    "...",
    "..HEAD",
    "HEAD..",
    "HEAD..HEAD..HEAD",
  ):
    with pytest.raises(ValueError):
      resolve_base(repo, invalid)
