"""Tests for git diff collection, NUL status parsing, and inline budget packing."""

import subprocess
import tempfile
import unittest
from pathlib import Path

from review_loop.git_diff import MAX_INLINE_DIFF_CHARS, collect_changes, resolve_base


def _git(repo: Path, *args: str) -> None:
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)  # noqa: S603, S607


def _git_init(repo: Path) -> None:
  subprocess.run(["git", "init", "-b", "main", str(repo)], check=True, capture_output=True)  # noqa: S603, S607
  _git(repo, "config", "user.email", "test@example.com")
  _git(repo, "config", "user.name", "Test")


def _git_commit_all(repo: Path, message: str) -> None:
  _git(repo, "add", "-A")
  _git(repo, "commit", "--no-gpg-sign", "-m", message)


class TestGitDiff(unittest.TestCase):
  def test_collect_changes_handles_renames_spaces_suffix_collision_and_untracked(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _git_init(repo)
      _git(repo, "config", "diff.mnemonicPrefix", "true")

      original = "pub fn alpha() -> u32 {\n  let x = 10;\n  let y = 20;\n  let z = 30;\n  x + y + z\n}\n"
      updated = "pub fn alpha() -> u32 {\n  let x = 10;\n  let y = 20;\n  let z = 31;\n  x + y + z\n}\n"
      (repo / "old name.rs").write_bytes(original.encode("utf-8"))
      (repo / "name.rs").write_text("pub fn root_name() {}\n", encoding="utf-8")
      (repo / "Cargo.lock").write_bytes(b"lock-v1\n")
      _git_commit_all(repo, "initial")

      (repo / "new b").mkdir()
      _git(repo, "mv", "old name.rs", "new b/name.rs")
      (repo / "new b/name.rs").write_bytes(updated.encode("utf-8"))
      (repo / "name.rs").write_text("pub fn root_name() { let _ = 1; }\n", encoding="utf-8")
      (repo / "Cargo.lock").write_bytes(b"lock-v2\n")
      (repo / "empty.txt").write_bytes(b"")
      (repo / "binary.bin").write_bytes(b"\x00\x01\x02")
      (repo / "large.rs").write_text("x" * (MAX_INLINE_DIFF_CHARS + 500), encoding="utf-8")

      bundle = collect_changes("HEAD", repo_root=repo)

      self.assertIn("new b/name.rs", bundle.changed_files)
      self.assertIn("name.rs", bundle.changed_files)
      self.assertIn("empty.txt", bundle.changed_files)
      self.assertIn("binary.bin", bundle.changed_files)
      self.assertIn("large.rs", bundle.omitted_files)
      self.assertNotIn("Cargo.lock", bundle.inline_diff)
      self.assertIn("b/new b/name.rs", bundle.inline_diff)
      self.assertTrue(any("renamed from old name.rs" in label for label in bundle.file_labels))

  def test_merge_base_worktree_mode_isolates_upstream_bumps_and_includes_dirty_fixes(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _git_init(repo)
      (repo / "Cargo.toml").write_text('[package]\nversion = "0.1.0"\n', encoding="utf-8")
      (repo / "lib.rs").write_text("pub fn v0() {}\n", encoding="utf-8")
      _git_commit_all(repo, "Initial main")

      _git(repo, "switch", "-c", "add-feature")
      (repo / "lib.rs").write_text("pub fn step1() {}\n", encoding="utf-8")
      _git_commit_all(repo, "Add step one")
      (repo / "step2.rs").write_text("pub fn step2() {}\n", encoding="utf-8")
      _git_commit_all(repo, "Add step two")

      _git(repo, "switch", "main")
      (repo / "Cargo.toml").write_text('[package]\nversion = "0.2.0"\n', encoding="utf-8")
      (repo / "upstream.rs").write_text("pub fn upstream_only() {}\n", encoding="utf-8")
      _git_commit_all(repo, "Bump version to 0.2.0 in CI")

      _git(repo, "switch", "add-feature")
      (repo / "lib.rs").write_text("pub fn step1_refined() {}\n", encoding="utf-8")
      (repo / "round1_test.rs").write_text("pub fn added_in_round1() {}\n", encoding="utf-8")

      bundle = collect_changes("main...", repo_root=repo)

      self.assertEqual(set(bundle.changed_files), {"lib.rs", "step2.rs", "round1_test.rs"})
      self.assertTrue(bundle.targets_worktree)
      self.assertNotIn("Cargo.toml", bundle.changed_files)
      self.assertNotIn("upstream.rs", bundle.changed_files)
      self.assertIn("step1_refined", bundle.inline_diff)
      self.assertIn("added_in_round1", bundle.inline_diff)
      self.assertEqual(len(bundle.commit_subjects), 2)
      self.assertTrue(bundle.commit_subjects[0].endswith("Add step one"))
      self.assertTrue(bundle.commit_subjects[1].endswith("Add step two"))

      committed_branch = collect_changes("main...add-feature", repo_root=repo)
      self.assertFalse(committed_branch.targets_worktree)
      self.assertEqual(set(committed_branch.changed_files), {"lib.rs", "step2.rs"})
      self.assertNotIn("step1_refined", committed_branch.inline_diff)
      self.assertEqual(len(committed_branch.commit_subjects), 2)

      tip_commit = collect_changes("HEAD~1..HEAD", repo_root=repo)
      self.assertFalse(tip_commit.targets_worktree)
      self.assertEqual(tip_commit.changed_files, ["step2.rs"])
      self.assertEqual(len(tip_commit.commit_subjects), 1)
      self.assertTrue(tip_commit.commit_subjects[0].endswith("Add step two"))

  def test_resolve_base_rejects_flag_injection_degenerate_ranges_and_unknown_revs(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _git_init(repo)
      (repo / "seed.txt").write_text("ok\n", encoding="utf-8")
      _git_commit_all(repo, "seed")

      for invalid in ("", "--output=evil", "HEAD~99", "..", "...", "..HEAD", "HEAD..", "HEAD..HEAD..HEAD"):
        with self.assertRaises(ValueError):
          resolve_base(repo, invalid)
