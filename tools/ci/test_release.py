"""Unit tests for multi-OS release version planning, release notes, packaging, checksums, and workflow invariants."""

import hashlib
import io
import json
import os
import re
import subprocess
import tarfile
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from typing import cast
from unittest.mock import patch

from tools.ci import config, release


USES_LINE_RE = re.compile(r"^\s*(?:-\s*)?uses:\s*([^\s#]+)")
PINNED_ACTION_RE = re.compile(r"^[^/]+/[^@]+@[0-9a-f]{40}$")


def _isolated_git_env() -> dict[str, str]:
  env = {
    k: v for k, v in os.environ.items() if not k.startswith("GIT_") and k not in {"GITHUB_SERVER_URL", "GITHUB_REPOSITORY"}
  }
  env["GIT_CONFIG_NOSYSTEM"] = "1"
  env["GIT_CONFIG_GLOBAL"] = os.devnull
  return env


def _run_test_git(repo: Path, *args: str) -> str:
  result = subprocess.run(  # noqa: S603
    ["git", *args],  # noqa: S607
    cwd=repo,
    env=_isolated_git_env(),
    check=True,
    capture_output=True,
    text=True,
    encoding="utf-8",
  )
  return result.stdout.strip()


def _write_release_manifest(repo: Path, cargo_version: str) -> None:
  (repo / "Cargo.toml").write_text(
    "[workspace]\n"
    "members = []\n\n"
    "[workspace.package]\n"
    f'version = "{cargo_version}"\n'
    'repository = "https://github.com/Eirik0/fractal-explorer"\n',
    encoding="utf-8",
  )


def _commit_all(repo: Path, message: str) -> None:
  _run_test_git(repo, "add", ".")
  _run_test_git(repo, "commit", "--no-gpg-sign", "-m", message)


class TestRelease(unittest.TestCase):
  def test_manifest_versions_and_release_workflow_invariants(self) -> None:
    major, minor = release.read_manifest_base_version()
    self.assertGreaterEqual(major, 0)
    self.assertGreaterEqual(minor, 0)

    for crate_manifest in sorted((config.REPO_ROOT / "crates").glob("*/Cargo.toml")):
      crate_data = tomllib.loads(crate_manifest.read_text(encoding="utf-8"))
      pkg = cast("dict[str, object]", crate_data["package"])
      self.assertEqual(
        pkg.get("version"),
        {"workspace": True},
        f"{crate_manifest.relative_to(config.REPO_ROOT)} must inherit version.workspace = true",
      )

    for npm_manifest in (config.REPO_ROOT / "package.json", config.REPO_ROOT / "fractal-explorer-ui" / "package.json"):
      npm_data = cast("dict[str, object]", json.loads(npm_manifest.read_text(encoding="utf-8")))
      self.assertNotIn(
        "version",
        npm_data,
        f"{npm_manifest.relative_to(config.REPO_ROOT)} must omit 'version' so root Cargo.toml stays the single version source",
      )

    with patch.dict(os.environ, _isolated_git_env(), clear=True):
      notes = release.render_release_notes(tag="v0.1.1", previous_tag="HEAD", repo_root=config.REPO_ROOT)
      self.assertIn("https://github.com/Eirik0/fractal-explorer/compare/HEAD...v0.1.1", notes)

    live_cfg = config.load_config()
    workflow_text = (config.REPO_ROOT / ".github" / "workflows" / "release.yaml").read_text(encoding="utf-8")
    self.assertIn("cancel-in-progress: false", workflow_text)
    self.assertIn("defaults:\n  run:\n    shell: bash\n", workflow_text)
    self.assertIn("if: github.ref == 'refs/heads/main'", workflow_text)
    self.assertEqual(workflow_text.count("fetch-depth: 0"), 2)
    self.assertEqual(workflow_text.count("fetch-tags: true"), 2)
    self.assertEqual(workflow_text.count("timeout-minutes:"), 3)
    self.assertIn("FRACTAL_EXPLORER_VERSION:", workflow_text)
    self.assertIn("cargo test --locked -p fractal_server --features embed-assets", workflow_text)
    self.assertIn("cargo build --locked -p fractal_server --release --features embed-assets", workflow_text)
    self.assertIn(f'NODE_VERSION: "{live_cfg.env["NODE_VERSION"]}"', workflow_text)
    self.assertIn(f'PYTHON_VERSION: "{live_cfg.env["PYTHON_VERSION"]}"', workflow_text)
    self.assertIn("--notes-file release-notes.md", workflow_text)
    self.assertNotIn("--generate-notes", workflow_text)
    self.assertNotIn("git push", workflow_text)

    for line in workflow_text.splitlines():
      match = USES_LINE_RE.match(line)
      if match is None:
        continue
      ref = match.group(1)
      if not ref.startswith("$/"):
        self.assertRegex(ref, PINNED_ACTION_RE, f"Unpinned action reference in release.yaml: {ref}")

  def test_workflows_partition_main_push_native_release_builds(self) -> None:
    workflows_dir = config.REPO_ROOT / ".github" / "workflows"
    main_push_native_release_workflows: list[str] = []
    for wf_path in sorted(workflows_dir.glob("*.yaml")):
      wf_text = wf_path.read_text(encoding="utf-8")
      triggers_on_push = bool(re.search(r"(?m)^  push:\s*$", wf_text))
      builds_native_server_release = "cargo build" in wf_text and "fractal_server" in wf_text and "--release" in wf_text
      if triggers_on_push and builds_native_server_release:
        main_push_native_release_workflows.append(wf_path.name)
    self.assertEqual(
      main_push_native_release_workflows,
      ["release.yaml"],
      "At most one workflow (release.yaml) may run native fractal_server --release LTO builds on push to main",
    )

  def test_release_version_planning_first_parent_and_minor_reset(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _run_test_git(repo, "init", "-b", "main")
      _run_test_git(repo, "config", "user.name", "Test")
      _run_test_git(repo, "config", "user.email", "test@example.com")

      _write_release_manifest(repo, "0.1.0")
      _commit_all(repo, "initial")
      (repo / "README.md").write_text("hello\n", encoding="utf-8")
      _commit_all(repo, "second")

      with patch.dict(os.environ, _isolated_git_env(), clear=True):
        # First release with zero tags starts at MAJOR.MINOR.0 regardless of commit count.
        first_plan = release.compute_release_plan(repo)
        self.assertTrue(first_plan.should_release)
        self.assertEqual(
          (first_plan.version, first_plan.tag, first_plan.previous_tag, first_plan.commits_since_last),
          ("0.1.0", "v0.1.0", None, 2),
        )

        _run_test_git(repo, "tag", "v0.1.0")
        skip_plan = release.compute_release_plan(repo)
        self.assertFalse(skip_plan.should_release)
        self.assertEqual(skip_plan.tag, "v0.1.0")

        # Multiple first-parent commits or PR merges between releases still increment PATCH sequentially by +1.
        _run_test_git(repo, "switch", "-c", "feature")
        for idx in range(3):
          (repo / f"f{idx}.txt").write_text(f"{idx}\n", encoding="utf-8")
          _commit_all(repo, f"feat {idx}")
        _run_test_git(repo, "switch", "main")
        _run_test_git(repo, "merge", "--no-ff", "--no-gpg-sign", "feature", "-m", "merge feature")
        (repo / "extra.txt").write_text("extra\n", encoding="utf-8")
        _commit_all(repo, "direct commit")
        pr_plan = release.compute_release_plan(repo)
        self.assertEqual((pr_plan.version, pr_plan.commits_since_last), ("0.1.1", 2))

        # Minor bump in manifest resets PATCH to 0, then next release increments sequentially 0 -> 1.
        _run_test_git(repo, "tag", "v0.1.1")
        _write_release_manifest(repo, "0.2.0")
        _commit_all(repo, "bump to 0.2.0")
        minor_plan = release.compute_release_plan(repo)
        self.assertEqual((minor_plan.version, minor_plan.tag), ("0.2.0", "v0.2.0"))

        _run_test_git(repo, "tag", "v0.2.0")
        (repo / "after.txt").write_text("after\n", encoding="utf-8")
        _commit_all(repo, "after minor")
        post_minor = release.compute_release_plan(repo)
        self.assertEqual((post_minor.version, post_minor.tag), ("0.2.1", "v0.2.1"))

  def test_release_version_planning_rejects_non_ancestor_and_invalid_manifests(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _run_test_git(repo, "init", "-b", "main")
      _run_test_git(repo, "config", "user.name", "Test")
      _run_test_git(repo, "config", "user.email", "test@example.com")

      _write_release_manifest(repo, "0.2.0")
      _commit_all(repo, "base")
      _run_test_git(repo, "tag", "v0.2.0")
      (repo / "main.txt").write_text("main\n", encoding="utf-8")
      _commit_all(repo, "main advance")

      _run_test_git(repo, "checkout", "--detach", "v0.2.0")
      (repo / "diverged.txt").write_text("div\n", encoding="utf-8")
      _commit_all(repo, "diverged")
      _run_test_git(repo, "tag", "v0.2.9")
      _run_test_git(repo, "switch", "main")

      with patch.dict(os.environ, _isolated_git_env(), clear=True):
        with self.assertRaisesRegex(ValueError, "not an ancestor"):
          release.compute_release_plan(repo)

        _run_test_git(repo, "tag", "-d", "v0.2.9")
        _write_release_manifest(repo, "0.1.0")
        with self.assertRaisesRegex(ValueError, "regressed"):
          release.compute_release_plan(repo)
        _write_release_manifest(repo, "0.2.5")
        with self.assertRaisesRegex(ValueError, "PATCH == 0"):
          release.compute_release_plan(repo)
        _write_release_manifest(repo, "v0.2.0")
        with self.assertRaisesRegex(ValueError, "Invalid manifest version"):
          release.compute_release_plan(repo)

  def test_release_archive_packaging_and_sha256_checksums(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      (root / "LICENSE").write_text("MIT\n", encoding="utf-8")
      (root / "README.md").write_text("# Fractal Explorer\n", encoding="utf-8")
      linux_bin = root / "fractal_explorer"
      linux_bin.write_bytes(b"ELF-binary")
      win_bin = root / "fractal_explorer.exe"
      win_bin.write_bytes(b"MZ-binary")
      dist = root / "dist"

      tar_path = release.package_release_archive(
        binary_path=linux_bin,
        output_dir=dist,
        version="0.1.151",
        target="linux-x86_64",
        repo_root=root,
      )
      with tarfile.open(tar_path, "r:gz") as tar:
        members = {m.name: m.mode for m in tar.getmembers()}
        self.assertEqual(members["fractal_explorer-0.1.151-linux-x86_64/fractal_explorer"], 0o755)
        self.assertIn("fractal_explorer-0.1.151-linux-x86_64/LICENSE", members)
        self.assertIn("fractal_explorer-0.1.151-linux-x86_64/README.md", members)

      zip_path = release.package_release_archive(
        binary_path=win_bin,
        output_dir=dist,
        version="0.1.151",
        target="windows-x86_64",
        repo_root=root,
      )
      with zipfile.ZipFile(zip_path, "r") as zf:
        names = set(zf.namelist())
        self.assertIn("fractal_explorer-0.1.151-windows-x86_64/fractal_explorer.exe", names)
        self.assertIn("fractal_explorer-0.1.151-windows-x86_64/LICENSE", names)

      checksums = release.write_sha256_checksums(dist)
      self.assertNotIn(b"\r\n", checksums.read_bytes())
      lines = checksums.read_text(encoding="utf-8").splitlines()
      self.assertEqual(len(lines), 2)
      expected_tar_sha = hashlib.sha256(tar_path.read_bytes()).hexdigest()
      expected_zip_sha = hashlib.sha256(zip_path.read_bytes()).hexdigest()
      self.assertEqual(lines, [f"{expected_tar_sha}  {tar_path.name}", f"{expected_zip_sha}  {zip_path.name}"])

  def test_release_verify_binary_version_and_plan_cli(self) -> None:
    ok_proc = subprocess.CompletedProcess(args=[], returncode=0, stdout="fractal_explorer 0.1.151\n", stderr="")
    bad_out = subprocess.CompletedProcess(args=[], returncode=0, stdout="fractal_explorer 0.1.0\n", stderr="")
    bad_code = subprocess.CompletedProcess(args=[], returncode=2, stdout="", stderr="failed")

    with patch.object(release.subprocess, "run", return_value=ok_proc):
      release.verify_binary_version(Path("fractal_explorer"), "0.1.151")
    with (
      patch.object(release.subprocess, "run", return_value=bad_out),
      self.assertRaisesRegex(RuntimeError, "Expected 'fractal_explorer 0.1.151'"),
    ):
      release.verify_binary_version(Path("fractal_explorer"), "0.1.151")
    with (
      patch.object(release.subprocess, "run", return_value=bad_code),
      self.assertRaisesRegex(RuntimeError, "exit=2"),
    ):
      release.verify_binary_version(Path("fractal_explorer"), "0.1.151")

    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      out_file = root / "output.txt"
      sum_file = root / "summary.md"
      plan = release.ReleasePlan(
        should_release=True,
        version="0.1.151",
        tag="v0.1.151",
        target_sha="a" * 40,
        previous_tag="v0.1.150",
        commits_since_last=1,
      )
      env = {"GITHUB_OUTPUT": str(out_file), "GITHUB_STEP_SUMMARY": str(sum_file)}
      with (
        patch.dict(os.environ, env, clear=False),
        patch.object(release, "compute_release_plan", return_value=plan),
        patch.object(release.sys, "argv", ["release.py", "plan"]),
        patch("sys.stdout", io.StringIO()),
      ):
        release.main()
      output_text = out_file.read_text(encoding="utf-8")
      self.assertIn("should_release=true\n", output_text)
      self.assertIn("version=0.1.151\n", output_text)
      self.assertIn("tag=v0.1.151\n", output_text)
      self.assertIn(f"target_sha={'a' * 40}\n", output_text)
      self.assertIn("previous_tag=v0.1.150\n", output_text)
      self.assertIn("Releasing `v0.1.151`", sum_file.read_text(encoding="utf-8"))

      init_out = root / "init_output.txt"
      init_sum = root / "init_summary.md"
      init_plan = release.ReleasePlan(
        should_release=True,
        version="0.1.1",
        tag="v0.1.1",
        target_sha="b" * 40,
        previous_tag=None,
        commits_since_last=1,
      )
      init_env = {"GITHUB_OUTPUT": str(init_out), "GITHUB_STEP_SUMMARY": str(init_sum)}
      with (
        patch.dict(os.environ, init_env, clear=False),
        patch.object(release, "compute_release_plan", return_value=init_plan),
        patch.object(release.sys, "argv", ["release.py", "plan"]),
        patch("sys.stdout", io.StringIO()),
      ):
        release.main()
      self.assertIn("previous_tag=\n", init_out.read_text(encoding="utf-8"))
      self.assertIn("- **Previous Tag:** `none`\n", init_sum.read_text(encoding="utf-8"))

  def test_release_package_checksums_and_notes_cli(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      (root / "LICENSE").write_text("MIT\n", encoding="utf-8")
      (root / "README.md").write_text("# Docs\n", encoding="utf-8")
      rel_dir = root / "target" / "release"
      rel_dir.mkdir(parents=True)
      (rel_dir / "fractal_explorer.exe").write_bytes(b"MZ")
      (rel_dir / "fractal_explorer").write_bytes(b"ELF")
      dist_dir = root / "dist"

      for target, expected_name in (
        ("windows-x86_64", "fractal_explorer.exe"),
        ("linux-x86_64", "fractal_explorer"),
      ):
        with (
          patch.object(release, "REPO_ROOT", root),
          patch.object(release, "verify_binary_version") as verify_mock,
          patch.object(release.sys, "argv", ["release.py", "package", "0.1.151", target, str(dist_dir)]),
          patch("sys.stdout", io.StringIO()),
        ):
          release.main()
        verify_mock.assert_called_once_with(rel_dir / expected_name, "0.1.151")

      with (
        patch.object(release.sys, "argv", ["release.py", "checksums", str(dist_dir)]),
        patch("sys.stdout", io.StringIO()),
      ):
        release.main()
      self.assertTrue((dist_dir / "SHA256SUMS.txt").is_file())

      notes_file = root / "release-notes.md"
      with (
        patch.object(release, "render_release_notes", return_value="## What's Changed\n\n- Test\n") as notes_mock,
        patch.object(release.sys, "argv", ["release.py", "notes", "v0.1.152", "v0.1.151", str(notes_file)]),
        patch("sys.stdout", io.StringIO()),
      ):
        release.main()
      notes_mock.assert_called_once_with(tag="v0.1.152", previous_tag="v0.1.151")
      self.assertEqual(notes_file.read_bytes(), b"## What's Changed\n\n- Test\n")

      with (
        patch.object(release, "render_release_notes", return_value="## What's Changed\n\n- Init\n") as init_notes_mock,
        patch.object(release.sys, "argv", ["release.py", "notes", "v0.1.1", "", str(notes_file)]),
        patch("sys.stdout", io.StringIO()),
      ):
        release.main()
      init_notes_mock.assert_called_once_with(tag="v0.1.1", previous_tag=None)

      with (
        patch.object(release.sys, "argv", ["release.py", "invalid"]),
        self.assertRaises(SystemExit),
      ):
        release.main()

  def test_render_release_notes_formats_prs_commits_and_changelog_without_handles(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _run_test_git(repo, "init", "-b", "main")
      _run_test_git(repo, "config", "user.name", "Test")
      _run_test_git(repo, "config", "user.email", "test@example.com")

      _write_release_manifest(repo, "0.1.0")
      _commit_all(repo, "Initial commit")
      _run_test_git(repo, "tag", "v0.1.1")

      # Multi-commit PR merge renders PR title with indented atomic commit sub-bullets.
      _run_test_git(repo, "switch", "-c", "pr-branch")
      (repo / "a1.txt").write_text("a1\n", encoding="utf-8")
      _commit_all(repo, "First atomic commit")
      (repo / "a2.txt").write_text("a2\n", encoding="utf-8")
      _commit_all(repo, "Second atomic commit")
      _run_test_git(repo, "switch", "main")
      _run_test_git(
        repo,
        "merge",
        "--no-ff",
        "--no-gpg-sign",
        "pr-branch",
        "-m",
        "Merge pull request #7 from Eirik0/pr-branch\n\nClean PR title  \n\nExtra body paragraph ignored",
      )

      # Single-commit PR whose commit subject matches PR title omits redundant sub-bullet.
      _run_test_git(repo, "switch", "-c", "single-pr")
      (repo / "s.txt").write_text("s\n", encoding="utf-8")
      _commit_all(repo, "Single commit PR")
      _run_test_git(repo, "switch", "main")
      _run_test_git(
        repo,
        "merge",
        "--no-ff",
        "--no-gpg-sign",
        "single-pr",
        "-m",
        "Merge pull request #8 from Eirik0/single-pr\n\nSingle commit PR",
      )

      # Empty-body PR merge falls back to merge subject and still lists its differing commit.
      _run_test_git(repo, "switch", "-c", "empty-body-pr")
      (repo / "c.txt").write_text("c\n", encoding="utf-8")
      _commit_all(repo, "Standalone branch commit")
      _run_test_git(repo, "switch", "main")
      _run_test_git(
        repo,
        "merge",
        "--no-ff",
        "--no-gpg-sign",
        "empty-body-pr",
        "-m",
        "Merge pull request #9 from Eirik0/empty-body-pr",
      )
      (repo / "b.txt").write_text("b\n", encoding="utf-8")
      _commit_all(repo, "Direct follow-up fix")

      ci_repo_url = "https://git.example.test/fork/fractal-explorer"
      ci_env = {
        **_isolated_git_env(),
        "GITHUB_SERVER_URL": "https://git.example.test/",
        "GITHUB_REPOSITORY": "/fork/fractal-explorer/",
      }
      with patch.dict(os.environ, ci_env, clear=True):
        incremental = release.render_release_notes(tag="v0.1.5", previous_tag="v0.1.1", repo_root=repo)
        self.assertEqual(
          incremental,
          "## What's Changed\n\n"
          f"- Clean PR title ([#7]({ci_repo_url}/pull/7))\n"
          "  - First atomic commit\n"
          "  - Second atomic commit\n"
          f"- Single commit PR ([#8]({ci_repo_url}/pull/8))\n"
          f"- Merge pull request #9 from Eirik0/empty-body-pr ([#9]({ci_repo_url}/pull/9))\n"
          "  - Standalone branch commit\n"
          "- Direct follow-up fix\n\n"
          f"**Full Changelog**: {ci_repo_url}/compare/v0.1.1...v0.1.5\n",
        )

      # Without GitHub Actions env vars, _read_repository_url falls back to Cargo.toml.
      cargo_repo_url = "https://github.com/Eirik0/fractal-explorer"
      with patch.dict(os.environ, _isolated_git_env(), clear=True):
        initial = release.render_release_notes(tag="v0.1.5", previous_tag=None, repo_root=repo)
        self.assertIn("- Initial commit\n", initial)
        self.assertIn(f"**Full Changelog**: {cargo_repo_url}/commits/v0.1.5\n", initial)
