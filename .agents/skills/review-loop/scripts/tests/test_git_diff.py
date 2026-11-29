"""Tests for git diff collection, NUL status parsing, and inline budget packing."""

import subprocess
import tempfile
import unittest
from pathlib import Path

from review_loop.git_diff import MAX_INLINE_DIFF_CHARS, collect_changes, validate_base_ref


def _git_init(repo: Path) -> None:
  subprocess.run(["git", "init", str(repo)], check=True, capture_output=True)  # noqa: S603, S607
  subprocess.run(["git", "-C", str(repo), "config", "user.email", "test@example.com"], check=True, capture_output=True)  # noqa: S603, S607
  subprocess.run(["git", "-C", str(repo), "config", "user.name", "Test"], check=True, capture_output=True)  # noqa: S603, S607


def _git_commit_all(repo: Path, message: str) -> None:
  subprocess.run(["git", "-C", str(repo), "add", "-A"], check=True, capture_output=True)  # noqa: S603, S607
  subprocess.run(["git", "-C", str(repo), "commit", "-m", message], check=True, capture_output=True)  # noqa: S603, S607


class TestGitDiff(unittest.TestCase):
  def test_collect_changes_handles_renames_spaces_mnemonic_prefix_and_untracked(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _git_init(repo)
      subprocess.run(["git", "-C", str(repo), "config", "diff.mnemonicPrefix", "true"], check=True, capture_output=True)  # noqa: S603, S607

      original = "pub fn alpha() -> u32 {\n  let x = 10;\n  let y = 20;\n  let z = 30;\n  x + y + z\n}\n"
      updated = "pub fn alpha() -> u32 {\n  let x = 10;\n  let y = 20;\n  let z = 31;\n  x + y + z\n}\n"
      (repo / "old name.rs").write_bytes(original.encode("utf-8"))
      (repo / "Cargo.lock").write_bytes(b"lock-v1\n")
      _git_commit_all(repo, "initial")

      (repo / "new b").mkdir()
      subprocess.run(["git", "-C", str(repo), "mv", "old name.rs", "new b/name.rs"], check=True, capture_output=True)  # noqa: S603, S607
      (repo / "new b/name.rs").write_bytes(updated.encode("utf-8"))
      (repo / "Cargo.lock").write_bytes(b"lock-v2\n")
      (repo / "empty.txt").write_bytes(b"")
      (repo / "binary.bin").write_bytes(b"\x00\x01\x02")
      (repo / "large.rs").write_text("x" * (MAX_INLINE_DIFF_CHARS + 500), encoding="utf-8")

      bundle = collect_changes("HEAD", repo_root=repo)

      self.assertIn("new b/name.rs", bundle.changed_files)
      self.assertIn("empty.txt", bundle.changed_files)
      self.assertIn("binary.bin", bundle.changed_files)
      self.assertIn("large.rs", bundle.omitted_files)
      self.assertNotIn("Cargo.lock", bundle.inline_diff)
      self.assertTrue(any("renamed from old name.rs" in label for label in bundle.file_labels))

  def test_validate_base_ref_rejects_flag_injection_and_unknown_revisions(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _git_init(repo)
      (repo / "seed.txt").write_text("ok\n", encoding="utf-8")
      _git_commit_all(repo, "seed")

      with self.assertRaises(ValueError):
        validate_base_ref(repo, "--output=evil")
      with self.assertRaises(ValueError):
        validate_base_ref(repo, "HEAD~99")
