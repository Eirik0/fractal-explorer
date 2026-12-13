"""Unit tests for tools.ci.release."""

import hashlib
import io
import subprocess
import tarfile
import zipfile
from pathlib import Path
from typing import cast

import pytest

from tools.ci import config, decoders, release


SHA1_HEX_LENGTH = 40
HEX_LOWER_CHARS = frozenset("0123456789abcdef")


def _extract_uses_target(line: str) -> str | None:
  stripped = line.lstrip()
  if stripped.startswith("-"):
    stripped = stripped[1:].lstrip()
  if not stripped.startswith("uses:"):
    return None
  rest = stripped.removeprefix("uses:").split("#", 1)[0].strip()
  return rest.split()[0] if rest else None


def _is_pinned_action(target: str) -> bool:
  ref, at, sha = target.partition("@")
  owner, slash, action = ref.partition("/")
  return (
    bool(at and slash and owner and action and "@" not in action)
    and len(sha) == SHA1_HEX_LENGTH
    and all(ch in HEX_LOWER_CHARS for ch in sha)
  )


def _run_test_git(repo: Path, *args: str) -> str:
  result = subprocess.run(
    ["git", *args],
    cwd=repo,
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
    'repository = "https://github.com/ExampleOrg/demo-app"\n',
    encoding="utf-8",
  )


def _commit_all(repo: Path, message: str) -> None:
  _run_test_git(repo, "add", ".")
  _run_test_git(repo, "commit", "--no-gpg-sign", "-m", message)


def _init_repo(repo: Path) -> None:
  _run_test_git(repo, "init", "-b", "main")
  _run_test_git(repo, "config", "user.name", "Test")
  _run_test_git(repo, "config", "user.email", "test@example.com")


def _read_live_host_metadata() -> tuple[str, str, str, tuple[Path, ...]]:
  cargo_doc = decoders.load_toml_object(
    (config.REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
  )
  ws_pkg = cast("dict[str, object]", cast("dict[str, object]", cargo_doc["workspace"])["package"])
  repo_url = str(ws_pkg["repository"]).rstrip("/")

  proj_doc = decoders.load_toml_object(
    (config.REPO_ROOT / "project.toml").read_text(encoding="utf-8")
  )
  proj_name = str(cast("dict[str, object]", proj_doc["project"])["name"])
  version_env = f"{proj_name.upper().replace('-', '_')}_VERSION"
  host_pkgs = cast("list[str]", cast("dict[str, object]", proj_doc["topology"])["host_packages"])
  host_crate = Path(host_pkgs[0]).name

  root_pkg = config.REPO_ROOT / "package.json"
  root_pkg_doc = decoders.load_json_object(root_pkg.read_text(encoding="utf-8"))
  workspaces = cast("list[str]", root_pkg_doc.get("workspaces", []))
  npm_manifests = (root_pkg, *(config.REPO_ROOT / ws / "package.json" for ws in workspaces))
  return repo_url, version_env, host_crate, npm_manifests


def test_manifest_versions_and_release_workflow_invariants() -> None:
  major, minor = release.read_manifest_base_version()
  assert major >= 0
  assert minor >= 0

  for crate_manifest in sorted((config.REPO_ROOT / "crates").glob("*/Cargo.toml")):
    crate_data = decoders.load_toml_object(crate_manifest.read_text(encoding="utf-8"))
    pkg = cast("dict[str, object]", crate_data["package"])
    assert pkg.get("version") == {"workspace": True}

  repo_url, version_env, host_crate, npm_manifests = _read_live_host_metadata()
  for npm_manifest in npm_manifests:
    npm_data = decoders.load_json_object(npm_manifest.read_text(encoding="utf-8"))
    assert "version" not in npm_data

  notes = release.render_release_notes(
    tag="v0.1.1", previous_tag="HEAD", repo_root=config.REPO_ROOT
  )
  assert f"{repo_url}/compare/HEAD...v0.1.1" in notes

  live_cfg = config.load_config()
  workflow_text = (config.REPO_ROOT / ".github" / "workflows" / "release.yaml").read_text(
    encoding="utf-8"
  )
  assert "cancel-in-progress: false" in workflow_text
  assert "defaults:\n  run:\n    shell: bash\n" in workflow_text
  assert "if: github.ref == 'refs/heads/main'" in workflow_text
  assert workflow_text.count("fetch-depth: 0") == 2
  assert workflow_text.count("fetch-tags: true") == 2
  assert workflow_text.count("timeout-minutes:") == 3
  assert f"{version_env}:" in workflow_text
  assert f"cargo test --locked -p {host_crate} --features embed-assets" in workflow_text
  assert f"cargo build --locked -p {host_crate} --release --features embed-assets" in workflow_text
  assert f'NODE_VERSION: "{live_cfg.env["NODE_VERSION"]}"' in workflow_text
  assert f'PYTHON_VERSION: "{live_cfg.env["PYTHON_VERSION"]}"' in workflow_text
  assert "--notes-file release-notes.md" in workflow_text
  assert "--generate-notes" not in workflow_text
  assert "git push" not in workflow_text

  for line in workflow_text.splitlines():
    uses_target = _extract_uses_target(line)
    if uses_target is not None and not uses_target.startswith("$/"):
      assert _is_pinned_action(uses_target)


def test_workflows_partition_main_push_native_release_builds() -> None:
  _, _, host_crate, _ = _read_live_host_metadata()
  workflows_dir = config.REPO_ROOT / ".github" / "workflows"
  main_push_native_release_workflows = [
    wf_path.name
    for wf_path in sorted(workflows_dir.glob("*.yaml"))
    for wf_text in (wf_path.read_text(encoding="utf-8"),)
    if any(ln.rstrip() == "  push:" for ln in wf_text.splitlines())
    and "cargo build" in wf_text
    and host_crate in wf_text
    and "--release" in wf_text
  ]
  assert main_push_native_release_workflows == ["release.yaml"]


def test_release_version_planning_first_parent_and_minor_reset(tmp_path: Path) -> None:
  _init_repo(tmp_path)
  _write_release_manifest(tmp_path, "0.1.0")
  _commit_all(tmp_path, "initial")
  (tmp_path / "README.md").write_text("hello\n", encoding="utf-8")
  _commit_all(tmp_path, "second")

  first_plan = release.compute_release_plan(tmp_path)
  assert first_plan.should_release
  assert (
    first_plan.version,
    first_plan.tag,
    first_plan.previous_tag,
    first_plan.commits_since_last,
  ) == (
    "0.1.0",
    "v0.1.0",
    None,
    2,
  )

  _run_test_git(tmp_path, "tag", "v0.1.0")
  skip_plan = release.compute_release_plan(tmp_path)
  assert not skip_plan.should_release
  assert skip_plan.tag == "v0.1.0"

  _run_test_git(tmp_path, "switch", "-c", "feature")
  for idx in range(3):
    (tmp_path / f"f{idx}.txt").write_text(f"{idx}\n", encoding="utf-8")
    _commit_all(tmp_path, f"feat {idx}")
  _run_test_git(tmp_path, "switch", "main")
  _run_test_git(tmp_path, "merge", "--no-ff", "--no-gpg-sign", "feature", "-m", "merge feature")
  (tmp_path / "extra.txt").write_text("extra\n", encoding="utf-8")
  _commit_all(tmp_path, "direct commit")
  pr_plan = release.compute_release_plan(tmp_path)
  assert (pr_plan.version, pr_plan.commits_since_last) == ("0.1.1", 2)

  _run_test_git(tmp_path, "tag", "v0.1.1")
  _write_release_manifest(tmp_path, "0.2.0")
  _commit_all(tmp_path, "bump to 0.2.0")
  minor_plan = release.compute_release_plan(tmp_path)
  assert (minor_plan.version, minor_plan.tag) == ("0.2.0", "v0.2.0")

  _run_test_git(tmp_path, "tag", "v0.2.0")
  (tmp_path / "after.txt").write_text("after\n", encoding="utf-8")
  _commit_all(tmp_path, "after minor")
  post_minor = release.compute_release_plan(tmp_path)
  assert (post_minor.version, post_minor.tag) == ("0.2.1", "v0.2.1")


def test_release_version_planning_rejects_non_ancestor_and_invalid_manifests(
  tmp_path: Path,
) -> None:
  _init_repo(tmp_path)
  _write_release_manifest(tmp_path, "0.2.0")
  _commit_all(tmp_path, "base")
  _run_test_git(tmp_path, "tag", "v0.2.0")
  (tmp_path / "main.txt").write_text("main\n", encoding="utf-8")
  _commit_all(tmp_path, "main advance")

  _run_test_git(tmp_path, "checkout", "--detach", "v0.2.0")
  (tmp_path / "diverged.txt").write_text("div\n", encoding="utf-8")
  _commit_all(tmp_path, "diverged")
  _run_test_git(tmp_path, "tag", "v0.2.9")
  _run_test_git(tmp_path, "switch", "main")

  with pytest.raises(ValueError, match="not an ancestor"):
    release.compute_release_plan(tmp_path)

  _run_test_git(tmp_path, "tag", "-d", "v0.2.9")
  _write_release_manifest(tmp_path, "0.1.0")
  with pytest.raises(ValueError, match="regressed"):
    release.compute_release_plan(tmp_path)
  _write_release_manifest(tmp_path, "0.2.5")
  with pytest.raises(ValueError, match="PATCH == 0"):
    release.compute_release_plan(tmp_path)
  _write_release_manifest(tmp_path, "v0.2.0")
  with pytest.raises(ValueError, match="Invalid manifest version"):
    release.compute_release_plan(tmp_path)


def test_release_archive_packaging_and_sha256_checksums(tmp_path: Path) -> None:
  (tmp_path / "LICENSE").write_text("MIT\n", encoding="utf-8")
  (tmp_path / "README.md").write_text("# Demo App\n", encoding="utf-8")
  (tmp_path / "project.toml").write_text(
    '[release]\narchive_prefix = "demo_app"\nbinary_name = "demo_app"\n',
    encoding="utf-8",
  )
  linux_bin = tmp_path / "demo_app"
  linux_bin.write_bytes(b"ELF-binary")
  win_bin = tmp_path / "demo_app.exe"
  win_bin.write_bytes(b"MZ-binary")
  dist = tmp_path / "dist"

  tar_path = release.package_release_archive(
    binary_path=linux_bin,
    output_dir=dist,
    version="0.1.151",
    target="linux-x86_64",
    repo_root=tmp_path,
  )
  with tarfile.open(tar_path, "r:gz") as tar:
    members = {m.name: m.mode for m in tar.getmembers()}
    assert members["demo_app-0.1.151-linux-x86_64/demo_app"] == 0o755
    assert "demo_app-0.1.151-linux-x86_64/LICENSE" in members
    assert "demo_app-0.1.151-linux-x86_64/README.md" in members

  zip_path = release.package_release_archive(
    binary_path=win_bin,
    output_dir=dist,
    version="0.1.151",
    target="windows-x86_64",
    repo_root=tmp_path,
  )
  with zipfile.ZipFile(zip_path, "r") as zf:
    names = set(zf.namelist())
    assert "demo_app-0.1.151-windows-x86_64/demo_app.exe" in names
    assert "demo_app-0.1.151-windows-x86_64/LICENSE" in names

  checksums = release.write_sha256_checksums(dist)
  assert b"\r\n" not in checksums.read_bytes()
  lines = checksums.read_text(encoding="utf-8").splitlines()
  expected_tar_sha = hashlib.sha256(tar_path.read_bytes()).hexdigest()
  expected_zip_sha = hashlib.sha256(zip_path.read_bytes()).hexdigest()
  assert lines == [f"{expected_tar_sha}  {tar_path.name}", f"{expected_zip_sha}  {zip_path.name}"]


def test_release_verify_binary_version(monkeypatch: pytest.MonkeyPatch) -> None:
  current_proc = subprocess.CompletedProcess(
    args=[], returncode=0, stdout="demo_app 0.1.151\n", stderr=""
  )

  def fake_run(*_args: object, **_kwargs: object) -> subprocess.CompletedProcess[str]:
    return current_proc

  monkeypatch.setattr(release.subprocess, "run", fake_run)
  release.verify_binary_version(Path("demo_app"), "0.1.151")

  current_proc = subprocess.CompletedProcess(
    args=[], returncode=0, stdout="demo_app 0.1.0\n", stderr=""
  )
  with pytest.raises(RuntimeError, match=r"Expected 'demo_app 0\.1\.151'"):
    release.verify_binary_version(Path("demo_app"), "0.1.151")

  current_proc = subprocess.CompletedProcess(args=[], returncode=2, stdout="", stderr="failed")
  with pytest.raises(RuntimeError, match="exit=2"):
    release.verify_binary_version(Path("demo_app"), "0.1.151")


def test_release_cli_exit_codes(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  out_file = tmp_path / "output.txt"
  sum_file = tmp_path / "summary.md"
  plan = release.ReleasePlan(True, "0.1.151", "v0.1.151", "a" * 40, "v0.1.150", 1)

  def fake_plan(_root: Path = tmp_path) -> release.ReleasePlan:
    return plan

  monkeypatch.setenv("GITHUB_OUTPUT", str(out_file))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(sum_file))
  monkeypatch.setattr(release, "compute_release_plan", fake_plan)
  assert release.run_cli(["plan"], out_stream=io.StringIO()) == 0
  output_text = out_file.read_text(encoding="utf-8")
  assert "should_release=true\n" in output_text
  assert "previous_tag=v0.1.150\n" in output_text
  assert "Releasing `v0.1.151`" in sum_file.read_text(encoding="utf-8")

  (tmp_path / "LICENSE").write_text("MIT\n", encoding="utf-8")
  (tmp_path / "README.md").write_text("# Docs\n", encoding="utf-8")
  (tmp_path / "project.toml").write_text(
    '[release]\narchive_prefix = "demo_app"\nbinary_name = "demo_app"\n',
    encoding="utf-8",
  )
  rel_dir = tmp_path / "target" / "release"
  rel_dir.mkdir(parents=True)
  (rel_dir / "demo_app.exe").write_bytes(b"MZ")
  (rel_dir / "demo_app").write_bytes(b"ELF")
  dist_dir = tmp_path / "dist"
  verified: list[tuple[Path, str]] = []

  def record_verify(binary_path: Path, expected_version: str) -> None:
    verified.append((binary_path, expected_version))

  monkeypatch.setattr(release, "REPO_ROOT", tmp_path)
  monkeypatch.setattr(release, "verify_binary_version", record_verify)

  assert (
    release.run_cli(
      ["package", "0.1.151", "windows-x86_64", str(dist_dir)], out_stream=io.StringIO()
    )
    == 0
  )
  assert (
    release.run_cli(["package", "0.1.151", "linux-x86_64", str(dist_dir)], out_stream=io.StringIO())
    == 0
  )
  assert verified == [
    (rel_dir / "demo_app.exe", "0.1.151"),
    (rel_dir / "demo_app", "0.1.151"),
  ]
  assert release.run_cli(["checksums", str(dist_dir)], out_stream=io.StringIO()) == 0
  assert (dist_dir / "SHA256SUMS.txt").is_file()

  notes_file = tmp_path / "release-notes.md"

  def fake_notes(*, tag: str, previous_tag: str | None) -> str:
    return f"# {tag} ({previous_tag})\n"

  monkeypatch.setattr(release, "render_release_notes", fake_notes)
  assert (
    release.run_cli(["notes", "v0.1.152", "v0.1.151", str(notes_file)], out_stream=io.StringIO())
    == 0
  )
  assert notes_file.read_bytes() == b"# v0.1.152 (v0.1.151)\n"

  assert release.run_cli(["invalid"], err_stream=io.StringIO()) == 2
  assert release.run_cli(["checksums", str(tmp_path / "empty_dist")], err_stream=io.StringIO()) == 1


def test_render_release_notes_formats_prs_commits_and_changelog(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  _init_repo(tmp_path)
  _write_release_manifest(tmp_path, "0.1.0")
  _commit_all(tmp_path, "Initial commit")
  _run_test_git(tmp_path, "tag", "v0.1.1")

  _run_test_git(tmp_path, "switch", "-c", "pr-branch")
  (tmp_path / "a1.txt").write_text("a1\n", encoding="utf-8")
  _commit_all(tmp_path, "First atomic commit")
  (tmp_path / "a2.txt").write_text("a2\n", encoding="utf-8")
  _commit_all(tmp_path, "Second atomic commit")
  _run_test_git(tmp_path, "switch", "main")
  _run_test_git(
    tmp_path,
    "merge",
    "--no-ff",
    "--no-gpg-sign",
    "pr-branch",
    "-m",
    (
      "Merge pull request #7 from ExampleOrg/pr-branch\n\nClean PR title  \n\n"
      "Extra body paragraph ignored"
    ),
  )

  _run_test_git(tmp_path, "switch", "-c", "single-pr")
  (tmp_path / "s.txt").write_text("s\n", encoding="utf-8")
  _commit_all(tmp_path, "Single commit PR")
  _run_test_git(tmp_path, "switch", "main")
  _run_test_git(
    tmp_path,
    "merge",
    "--no-ff",
    "--no-gpg-sign",
    "single-pr",
    "-m",
    "Merge pull request #8 from ExampleOrg/single-pr\n\nSingle commit PR",
  )

  _run_test_git(tmp_path, "switch", "-c", "empty-body-pr")
  (tmp_path / "c.txt").write_text("c\n", encoding="utf-8")
  _commit_all(tmp_path, "Standalone branch commit")
  _run_test_git(tmp_path, "switch", "main")
  _run_test_git(
    tmp_path,
    "merge",
    "--no-ff",
    "--no-gpg-sign",
    "empty-body-pr",
    "-m",
    "Merge pull request #9 from ExampleOrg/empty-body-pr",
  )
  (tmp_path / "b.txt").write_text("b\n", encoding="utf-8")
  _commit_all(tmp_path, "Direct follow-up fix")

  ci_repo_url = "https://git.example.test/fork/demo-app"
  monkeypatch.setenv("GITHUB_SERVER_URL", "https://git.example.test/")
  monkeypatch.setenv("GITHUB_REPOSITORY", "/fork/demo-app/")
  incremental = release.render_release_notes(
    tag="v0.1.5", previous_tag="v0.1.1", repo_root=tmp_path
  )
  assert incremental == (
    "## What's Changed\n\n"
    f"- Clean PR title ([#7]({ci_repo_url}/pull/7))\n"
    "  - First atomic commit\n"
    "  - Second atomic commit\n"
    f"- Single commit PR ([#8]({ci_repo_url}/pull/8))\n"
    f"- Merge pull request #9 from ExampleOrg/empty-body-pr ([#9]({ci_repo_url}/pull/9))\n"
    "  - Standalone branch commit\n"
    "- Direct follow-up fix\n\n"
    f"**Full Changelog**: {ci_repo_url}/compare/v0.1.1...v0.1.5\n"
  )

  monkeypatch.delenv("GITHUB_SERVER_URL", raising=False)
  monkeypatch.delenv("GITHUB_REPOSITORY", raising=False)
  initial = release.render_release_notes(tag="v0.1.5", previous_tag=None, repo_root=tmp_path)
  assert "- Initial commit\n" in initial
  assert "**Full Changelog**: https://github.com/ExampleOrg/demo-app/commits/v0.1.5\n" in initial
