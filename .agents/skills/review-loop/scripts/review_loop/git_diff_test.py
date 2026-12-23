"""Tests for git diff collection, NUL status parsing, TARSKI_BIN handoff, and budget packing."""

import os
import subprocess
from pathlib import Path

import pytest

from review_loop import git_diff
from review_loop.git_diff import (
  MAX_INLINE_DIFF_CHARS,
  MAX_UNTRACKED_FILE_BYTES,
  capture_worktree_tree_sha,
  collect_changes,
  collect_changes_from_trees,
  is_valid_git_tree,
  resolve_base,
  resolve_tarski_binary,
)
from review_loop.testing.git_repo import git_commit_all, init_git_repo, run_git_command


def test_collect_changes_handles_renames_spaces_lockfiles_and_untracked(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  run_git_command(repo, "config", "diff.mnemonicPrefix", "true")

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
  run_git_command(repo, "mv", "old name.rs", "new b/name.rs")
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

  run_git_command(repo, "switch", "-c", "add-feature")
  (repo / "lib.rs").write_text("pub fn step1() {}\n", encoding="utf-8")
  git_commit_all(repo, "Add step one")
  (repo / "step2.rs").write_text("pub fn step2() {}\n", encoding="utf-8")
  git_commit_all(repo, "Add step two")

  run_git_command(repo, "switch", "main")
  (repo / "Cargo.toml").write_text('[package]\nversion = "0.2.0"\n', encoding="utf-8")
  (repo / "upstream.rs").write_text("pub fn upstream_only() {}\n", encoding="utf-8")
  git_commit_all(repo, "Bump version to 0.2.0 in CI")

  run_git_command(repo, "switch", "add-feature")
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


def test_resolve_tarski_binary_handoff_and_relative_override(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  prebuilt = tmp_path / "prebuilt-bin"
  prebuilt.write_bytes(b"binary")
  monkeypatch.setenv("TARSKI_BIN", str(prebuilt))
  assert resolve_tarski_binary(tmp_path) == prebuilt

  host_root = tmp_path / "host_checkout"
  relative_bin_subpath = Path("tools") / "tarski" / "target" / "debug" / "tarski_stub"
  host_bin = host_root / relative_bin_subpath
  host_bin.parent.mkdir(parents=True, exist_ok=True)
  host_bin.write_bytes(b"ci-prebuilt")
  isolated_repo = tmp_path / "isolated_target_repo"
  isolated_repo.mkdir()
  monkeypatch.setattr(git_diff, "DEFAULT_REPO_ROOT", host_root)
  monkeypatch.setenv("TARSKI_BIN", relative_bin_subpath.as_posix())
  assert resolve_tarski_binary(isolated_repo) == host_bin

  digest_calls: list[list[str]] = []

  def fake_digest(command: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    digest_calls.append(command)
    return subprocess.CompletedProcess(command, 0, '{"ok":true}', "")

  monkeypatch.setattr(git_diff.subprocess, "run", fake_digest)
  assert git_diff.run_tarski_digest("{}", repo_root=isolated_repo) == '{"ok":true}'
  assert digest_calls == [[str(host_bin), "--root", str(isolated_repo), "digest"]]

  monkeypatch.setenv("TARSKI_BIN", "tools/tarski/target/debug/missing_stub")
  with pytest.raises(FileNotFoundError, match="TARSKI_BIN points to missing executable"):
    resolve_tarski_binary(isolated_repo)

  untrusted_cwd = tmp_path / "untrusted_cwd"
  untrusted_cwd.mkdir()
  (untrusted_cwd / "rogue_bin").write_bytes(b"rogue")
  monkeypatch.chdir(untrusted_cwd)
  monkeypatch.setenv("TARSKI_BIN", "rogue_bin")
  with pytest.raises(FileNotFoundError, match="TARSKI_BIN points to missing executable"):
    resolve_tarski_binary(isolated_repo)

  monkeypatch.setenv("TARSKI_BIN", "../untrusted_cwd/rogue_bin")
  with pytest.raises(FileNotFoundError, match="TARSKI_BIN points to missing executable"):
    resolve_tarski_binary(isolated_repo)

  monkeypatch.setenv("TARSKI_BIN", str(tmp_path / "missing-tarski"))
  with pytest.raises(FileNotFoundError, match="TARSKI_BIN points to missing executable"):
    resolve_tarski_binary(tmp_path)


def test_resolve_tarski_binary_warm_reuse_and_auto_build(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  lint_dir = tmp_path / "tools" / "tarski"
  (lint_dir / "src").mkdir(parents=True)
  source_file = lint_dir / "src" / "main.rs"
  source_file.write_text("fn main() {}\n", encoding="utf-8")
  (lint_dir / "Cargo.toml").write_text('[package]\nname = "tarski"\n', encoding="utf-8")

  exe_name = "tarski.exe" if os.name == "nt" else "tarski"
  compiled = lint_dir / "target" / "debug" / exe_name
  cargo_calls: list[tuple[list[str], object]] = []

  def fake_build(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
    cargo_calls.append((command, kwargs.get("cwd")))
    compiled.parent.mkdir(parents=True, exist_ok=True)
    compiled.write_bytes(b"built")
    now_ns = (
      max(source_file.stat().st_mtime_ns, (lint_dir / "Cargo.toml").stat().st_mtime_ns) + 1_000
    )
    os.utime(compiled, ns=(now_ns, now_ns))
    return subprocess.CompletedProcess(command, 0, "", "")

  monkeypatch.setattr(git_diff, "resolve_executable", lambda name: f"/usr/bin/{name}")
  monkeypatch.setattr(git_diff.subprocess, "run", fake_build)

  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 1
  assert cargo_calls[0][0][:4] == ["/usr/bin/cargo", "build", "--quiet", "--locked"]
  assert cargo_calls[0][1] == tmp_path

  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 1

  test_rs = lint_dir / "src" / "main_test.rs"
  test_rs.write_text("#[test]\nfn smoke() {}\n", encoding="utf-8")
  newer_ns = compiled.stat().st_mtime_ns + 10_000_000
  os.utime(test_rs, ns=(newer_ns, newer_ns))
  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 1

  monkeypatch.setattr(
    git_diff.subprocess,
    "run",
    lambda command, **_kw: subprocess.CompletedProcess(command, 1, "", "digest parse failure"),
  )
  with pytest.raises(RuntimeError, match="digest parse failure"):
    git_diff.run_tarski_digest("{}", repo_root=tmp_path)


def test_resolve_tarski_binary_tracks_workspace_core_and_ignores_lsp(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  lint_dir = tmp_path / "tools" / "tarski"
  bin_source = lint_dir / "crates" / "tarski" / "src" / "main.rs"
  core_source = lint_dir / "crates" / "tarski_core" / "src" / "lib.rs"
  lsp_source = lint_dir / "crates" / "tarski_lsp" / "src" / "lib.rs"
  for path in (bin_source, core_source, lsp_source):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("pub fn ok() {}\n", encoding="utf-8")
  (lint_dir / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
  (lint_dir / "crates" / "tarski" / "Cargo.toml").write_text(
    '[package]\nname = "tarski"\n', encoding="utf-8"
  )
  core_manifest = lint_dir / "crates" / "tarski_core" / "Cargo.toml"
  core_manifest.write_text('[package]\nname = "tarski_core"\n', encoding="utf-8")

  exe_name = "tarski.exe" if os.name == "nt" else "tarski"
  compiled = lint_dir / "target" / "debug" / exe_name
  cargo_calls: list[list[str]] = []

  def fake_build(command: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    cargo_calls.append(command)
    compiled.parent.mkdir(parents=True, exist_ok=True)
    compiled.write_bytes(b"built")
    newest = max(p.stat().st_mtime_ns for p in (bin_source, core_source, core_manifest)) + 1_000_000
    os.utime(compiled, ns=(newest, newest))
    return subprocess.CompletedProcess(command, 0, "", "")

  monkeypatch.setattr(git_diff, "resolve_executable", lambda name: f"/usr/bin/{name}")
  monkeypatch.setattr(git_diff.subprocess, "run", fake_build)

  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 1
  assert cargo_calls[0][-2:] == ["--bin", "tarski"]

  future_ns = compiled.stat().st_mtime_ns + 10_000_000
  os.utime(lsp_source, ns=(future_ns, future_ns))
  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 1

  os.utime(core_source, ns=(future_ns + 10_000_000, future_ns + 10_000_000))
  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 2


def test_collect_changes_preserves_tracked_marker_text_and_commit_range_omission(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "keep.rs").write_text("pub const V: u32 = 0;\n", encoding="utf-8")
  (repo / "gone.rs").write_text("pub const GONE: u32 = 1;\n" * 2_500, encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_command(repo, "switch", "-c", "typed-chunks")
  (repo / "keep.rs").write_text(
    'pub const MSG: &str = "foo; inspect via read_file)";\n' + ("pub const X: u32 = 1;\n" * 20),
    encoding="utf-8",
  )
  (repo / "gone.rs").unlink()
  git_commit_all(repo, "edit keep and delete gone")

  # Mutate the worktree after committing so targets_worktree=False must ignore live disk state.
  (repo / "keep.rs").unlink()
  range_bundle = collect_changes("main..HEAD", repo_root=repo)
  by_path = {chunk.path: chunk for chunk in range_bundle.file_chunks}
  assert by_path["keep.rs"].can_omit is True
  assert by_path["keep.rs"].pre_omitted is False
  assert by_path["gone.rs"].can_omit is False


def test_capture_worktree_tree_sha_and_tree_diff_isolate_index_and_untracked_files(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "tracked.rs").write_text("pub fn v0() -> u32 { 0 }\n", encoding="utf-8")
  git_commit_all(repo, "init")

  (repo / "tracked.rs").write_text("pub fn v1() -> u32 { 1 }\n", encoding="utf-8")
  run_git_command(repo, "add", "tracked.rs")
  (repo / "tracked.rs").write_text("pub fn v1_unstaged() -> u32 { 2 }\n", encoding="utf-8")
  (repo / "untracked_stable.rs").write_text("pub const STABLE: u32 = 1;\n", encoding="utf-8")
  (repo / "untracked_edited.rs").write_text("pub const VAL: u32 = 1;\n", encoding="utf-8")
  cache_file = repo / ".cache" / "review_loop_pass1.json"
  cache_file.parent.mkdir(parents=True, exist_ok=True)
  cache_file.write_text('{"stub": true}\n', encoding="utf-8")

  cached_before = git_diff.run_git(repo, "diff", "--cached")
  assert "pub fn v1()" in cached_before
  pass1_tree = capture_worktree_tree_sha(repo)
  assert is_valid_git_tree(repo, pass1_tree)
  assert not is_valid_git_tree(repo, "HEAD")
  assert not is_valid_git_tree(repo, "deadbeef" * 5)
  assert not is_valid_git_tree(repo, "--bad")
  assert git_diff.run_git(repo, "diff", "--cached") == cached_before

  (repo / "untracked_edited.rs").write_text("pub const VAL: u32 = 9;\n", encoding="utf-8")
  (repo / "new_pass2.rs").write_text("pub fn pass2_only() {}\n", encoding="utf-8")
  pass2_tree = capture_worktree_tree_sha(repo)

  delta = collect_changes_from_trees(pass1_tree, pass2_tree, repo_root=repo)
  assert set(delta.changed_files) == {"untracked_edited.rs", "new_pass2.rs"}
  assert "tracked.rs" not in delta.changed_files
  assert "untracked_stable.rs" not in delta.changed_files
  assert ".cache/review_loop_pass1.json" not in delta.changed_files
  assert "pub const VAL: u32 = 9;" in delta.inline_diff
  assert "pub fn pass2_only()" in delta.inline_diff

  with pytest.raises(ValueError, match="Invalid or unavailable base git tree"):
    collect_changes_from_trees("0" * 40, pass2_tree, repo_root=repo)

  # Also verify repos whose .gitignore ignores .cache/ succeed cleanly.
  (repo / ".gitignore").write_text(".cache/\n", encoding="utf-8")
  git_commit_all(repo, "add gitignore")
  cache_file.write_text('{"stub": 2}\n', encoding="utf-8")
  ignored_tree = capture_worktree_tree_sha(repo)
  assert is_valid_git_tree(repo, ignored_tree)


def test_capture_worktree_tree_sha_preserves_tracked_ignored_files_and_bounds_oversized_untracked(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / ".gitignore").write_text(".cache/\nignored_tracked.rs\n", encoding="utf-8")
  (repo / "ignored_tracked.rs").write_text("pub const IGN: u32 = 1;\n", encoding="utf-8")
  run_git_command(repo, "add", ".gitignore")
  run_git_command(repo, "add", "-f", "ignored_tracked.rs")
  run_git_command(repo, "commit", "--no-gpg-sign", "-m", "track ignored fixture")
  (repo / "huge_dump.txt").write_text("d" * (MAX_UNTRACKED_FILE_BYTES + 1_024), encoding="utf-8")

  ignored_p1 = capture_worktree_tree_sha(repo)
  assert is_valid_git_tree(repo, ignored_p1)
  (repo / "ignored_tracked.rs").write_text("pub const IGN: u32 = 2;\n", encoding="utf-8")
  (repo / "huge_dump.txt").write_text("e" * (MAX_UNTRACKED_FILE_BYTES + 1_024), encoding="utf-8")
  (repo / "huge_pass2.rs").write_text("x" * (MAX_UNTRACKED_FILE_BYTES + 2_048), encoding="utf-8")
  ignored_p2 = capture_worktree_tree_sha(repo)

  bounded_delta = collect_changes_from_trees(ignored_p1, ignored_p2, repo_root=repo)
  assert set(bounded_delta.changed_files) == {
    "ignored_tracked.rs",
    "huge_dump.txt",
    "huge_pass2.rs",
  }
  assert "pub const IGN: u32 = 2;" in bounded_delta.inline_diff
  assert set(bounded_delta.omitted_files) == {"huge_dump.txt", "huge_pass2.rs"}
  assert ("x" * 200) not in bounded_delta.inline_diff


def test_collect_changes_packs_smaller_same_tier_prod_files_before_giant_prod_file(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "a_giant.rs").write_text("pub fn giant() {}\n", encoding="utf-8")
  (repo / "z_small_one.rs").write_text("pub fn one() {}\n", encoding="utf-8")
  (repo / "z_small_two.rs").write_text("pub fn two() {}\n", encoding="utf-8")
  git_commit_all(repo, "init")

  (repo / "a_giant.rs").write_text(
    "pub fn giant() {\n" + ("  let _ = 1;\n" * 4_500) + "}\n",
    encoding="utf-8",
  )
  (repo / "z_small_one.rs").write_text(
    "pub fn one() {\n" + ("  let _ = 2;\n" * 900) + "}\n",
    encoding="utf-8",
  )
  (repo / "z_small_two.rs").write_text(
    "pub fn two() {\n" + ("  let _ = 3;\n" * 900) + "}\n",
    encoding="utf-8",
  )

  bundle = collect_changes("HEAD", repo_root=repo)
  assert "b/z_small_one.rs" in bundle.inline_diff
  assert "b/z_small_two.rs" in bundle.inline_diff
  assert bundle.omitted_files == ["a_giant.rs"]


def test_is_test_path_recognizes_testing_dirs_and_rejects_legacy_suffixes() -> None:
  assert git_diff.is_test_path("tools/testing/fake_dom.ts")
  assert git_diff.is_test_path("tools/tarski/crates/tarski_core/src/testing.rs")
  assert git_diff.is_test_path("crates/core/src/view_test/testing.rs")
  assert git_diff.is_test_path("crates/core/src/view_test/cases_test.rs")
  assert git_diff.is_test_path("tools/conftest.py")
  assert not git_diff.is_test_path("tools/tarski/crates/tarski_core/src/topology/test_layout.rs")
  assert not git_diff.is_test_path("tools/tarski/crates/tarski_core/src/topology/prop_hygiene.rs")
  assert not git_diff.is_test_path("crates/core/src/attesting.rs")
  assert not git_diff.is_test_path("tools/dom_test_support.ts")
  assert not git_diff.is_test_path("ui/src/probe.test.ts")
  assert not git_diff.is_test_path("ui/src/test.utils.ts")
  assert not git_diff.is_test_path("ui/src/renderer.ts")
