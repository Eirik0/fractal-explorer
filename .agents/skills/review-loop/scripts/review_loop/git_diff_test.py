"""Tests for git diff collection, NUL status parsing, TARSKI_BIN handoff, and budget packing."""

import os
import subprocess
from pathlib import Path

import pytest

from review_loop import git_diff
from review_loop.git_diff import (
  MAX_INLINE_DIFF_CHARS,
  collect_changes,
  resolve_base,
  resolve_tarski_binary,
  slice_diff_bundle,
)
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


def test_resolve_tarski_binary_handoff_and_relative_override(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  prebuilt = tmp_path / "prebuilt-bin"
  prebuilt.write_bytes(b"binary")
  monkeypatch.setenv("TARSKI_BIN", str(prebuilt))
  assert resolve_tarski_binary(tmp_path) == prebuilt

  host_root = tmp_path / "host_checkout"
  rel_bin_subpath = Path("tools") / "tarski" / "target" / "debug" / "tarski_stub"
  host_bin = host_root / rel_bin_subpath
  host_bin.parent.mkdir(parents=True, exist_ok=True)
  host_bin.write_bytes(b"ci-prebuilt")
  isolated_repo = tmp_path / "isolated_target_repo"
  isolated_repo.mkdir()
  monkeypatch.setattr(git_diff, "DEFAULT_REPO_ROOT", host_root)
  monkeypatch.setenv("TARSKI_BIN", rel_bin_subpath.as_posix())
  assert resolve_tarski_binary(isolated_repo) == host_bin

  digest_calls: list[list[str]] = []

  def fake_digest(cmd: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    digest_calls.append(cmd)
    return subprocess.CompletedProcess(cmd, 0, '{"ok":true}', "")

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
  src_file = lint_dir / "src" / "main.rs"
  src_file.write_text("fn main() {}\n", encoding="utf-8")
  (lint_dir / "Cargo.toml").write_text('[package]\nname = "tarski"\n', encoding="utf-8")

  exe_name = "tarski.exe" if os.name == "nt" else "tarski"
  compiled = lint_dir / "target" / "debug" / exe_name
  cargo_calls: list[tuple[list[str], object]] = []

  def fake_build(cmd: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
    cargo_calls.append((cmd, kwargs.get("cwd")))
    compiled.parent.mkdir(parents=True, exist_ok=True)
    compiled.write_bytes(b"built")
    now_ns = max(src_file.stat().st_mtime_ns, (lint_dir / "Cargo.toml").stat().st_mtime_ns) + 1_000
    os.utime(compiled, ns=(now_ns, now_ns))
    return subprocess.CompletedProcess(cmd, 0, "", "")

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
    lambda cmd, **_kw: subprocess.CompletedProcess(cmd, 1, "", "digest parse failure"),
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
  bin_src = lint_dir / "crates" / "tarski" / "src" / "main.rs"
  core_src = lint_dir / "crates" / "tarski_core" / "src" / "lib.rs"
  lsp_src = lint_dir / "crates" / "tarski_lsp" / "src" / "lib.rs"
  for path in (bin_src, core_src, lsp_src):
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

  def fake_build(cmd: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    cargo_calls.append(cmd)
    compiled.parent.mkdir(parents=True, exist_ok=True)
    compiled.write_bytes(b"built")
    newest = max(p.stat().st_mtime_ns for p in (bin_src, core_src, core_manifest)) + 1_000_000
    os.utime(compiled, ns=(newest, newest))
    return subprocess.CompletedProcess(cmd, 0, "", "")

  monkeypatch.setattr(git_diff, "resolve_executable", lambda name: f"/usr/bin/{name}")
  monkeypatch.setattr(git_diff.subprocess, "run", fake_build)

  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 1
  assert cargo_calls[0][-2:] == ["--bin", "tarski"]

  future_ns = compiled.stat().st_mtime_ns + 10_000_000
  os.utime(lsp_src, ns=(future_ns, future_ns))
  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 1

  os.utime(core_src, ns=(future_ns + 10_000_000, future_ns + 10_000_000))
  assert resolve_tarski_binary(tmp_path) == compiled
  assert len(cargo_calls) == 2


def test_collect_changes_and_slice_preserve_tracked_marker_text_and_commit_range_omission(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "keep.rs").write_text("pub const V: u32 = 0;\n", encoding="utf-8")
  (repo / "gone.rs").write_text("pub const GONE: u32 = 1;\n" * 2_500, encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "typed-chunks")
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

  sliced = slice_diff_bundle(range_bundle, ("keep.rs",))
  assert sliced.is_focus_sliced is True
  assert sliced.omitted_files == ()
  assert "inspect via read_file" in sliced.inline_diff
  assert "gone.rs" not in sliced.inline_diff
