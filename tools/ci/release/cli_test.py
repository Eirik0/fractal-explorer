"""Unit tests for tools.ci.release.cli."""

import hashlib
import io
import subprocess
import tarfile
import zipfile
from pathlib import Path
from typing import cast

import pytest

from tools.ci import config, decoders
from tools.ci.release import cli as release, scope as release_scope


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
    and all(char in HEX_LOWER_CHARS for char in sha)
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
  cargo_document = decoders.load_toml_object(
    (config.REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
  )
  workspace_package = cast(
    "dict[str, object]", cast("dict[str, object]", cargo_document["workspace"])["package"]
  )
  repo_url = str(workspace_package["repository"]).rstrip("/")

  project_document = decoders.load_toml_object(
    (config.REPO_ROOT / "project.toml").read_text(encoding="utf-8")
  )
  project_name = str(cast("dict[str, object]", project_document["project"])["name"])
  version_env = f"{project_name.upper().replace('-', '_')}_VERSION"
  host_packages = cast(
    "list[str]", cast("dict[str, object]", project_document["topology"])["host_packages"]
  )
  host_crate = Path(host_packages[0]).name

  root_package = config.REPO_ROOT / "package.json"
  root_package_document = decoders.load_json_object(root_package.read_text(encoding="utf-8"))
  workspaces = cast("list[str]", root_package_document.get("workspaces", []))
  npm_manifests = (
    root_package,
    *(config.REPO_ROOT / workspace / "package.json" for workspace in workspaces),
  )
  return repo_url, version_env, host_crate, npm_manifests


@pytest.mark.live_repo
def test_manifest_versions_and_release_workflow_invariants() -> None:
  major, minor = release.read_manifest_base_version()
  assert major >= 0
  assert minor >= 0

  for crate_manifest in sorted((config.REPO_ROOT / "crates").glob("*/Cargo.toml")):
    crate_data = decoders.load_toml_object(crate_manifest.read_text(encoding="utf-8"))
    package = cast("dict[str, object]", crate_data["package"])
    assert package.get("version") == {"workspace": True}

  bundle = release_scope.load_project_release_bundle(config.REPO_ROOT)
  assert bundle.primary_scope.is_scoped()
  assert bundle.pages is not None and bundle.pages.scope.is_scoped()
  for subproject in bundle.subprojects:
    sub_major, sub_minor = release_scope.read_manifest_base_version(
      config.REPO_ROOT, subproject.manifest_path
    )
    assert sub_major >= 0
    assert sub_minor >= 0
    sub_manifest = config.REPO_ROOT / subproject.manifest_path
    if sub_manifest.name == "Cargo.toml":
      subproject_document = decoders.load_toml_object(sub_manifest.read_text(encoding="utf-8"))
      if isinstance(subproject_document.get("workspace"), dict):
        for member_manifest in sorted((sub_manifest.parent / "crates").glob("*/Cargo.toml")):
          member_document = decoders.load_toml_object(member_manifest.read_text(encoding="utf-8"))
          member_package = cast("dict[str, object]", member_document["package"])
          assert member_package.get("version") == {"workspace": True}

  repo_url, version_env, host_crate, npm_manifests = _read_live_host_metadata()
  for npm_manifest in npm_manifests:
    npm_data = decoders.load_json_object(npm_manifest.read_text(encoding="utf-8"))
    assert "version" not in npm_data

  notes = release.render_release_notes(
    tag="v0.1.1", previous_tag="HEAD", repo_root=config.REPO_ROOT
  )
  assert f"{repo_url}/compare/HEAD...v0.1.1" in notes

  live_config = config.load_config()
  workflow_text = (config.REPO_ROOT / ".github" / "workflows" / "release.yaml").read_text(
    encoding="utf-8"
  )
  assert "cancel-in-progress: false" in workflow_text
  assert "defaults:\n  run:\n    shell: bash\n" in workflow_text
  assert "if: github.ref == 'refs/heads/main'" in workflow_text
  assert workflow_text.count("fetch-depth: 0") == 2
  assert workflow_text.count("fetch-tags: true") == 2
  assert workflow_text.count("timeout-minutes:") == 6
  assert all(
    token in workflow_text
    for token in (
      "has_subproject_tags:",
      "subproject_tags:",
      "should_deploy_pages:",
      "pages_tag:",
      "build-pages:",
      "deploy-pages:",
      "tag-subprojects:",
      f"{version_env}:",
      f"cargo test --locked -p {host_crate} --features embed-assets",
      f"cargo build --locked -p {host_crate} --release --features embed-assets",
      f'NODE_VERSION: "{live_config.env["NODE_VERSION"]}"',
      f'PYTHON_VERSION: "{live_config.env["PYTHON_VERSION"]}"',
      f'RUST_NIGHTLY_TOOLCHAIN: "{live_config.env["RUST_NIGHTLY_TOOLCHAIN"]}"',
      "--notes-file release-notes.md",
    )
  )
  assert "--generate-notes" not in workflow_text
  assert "git push" not in workflow_text

  for line in workflow_text.splitlines():
    uses_target = _extract_uses_target(line)
    if uses_target is not None and not uses_target.startswith("$/"):
      assert _is_pinned_action(uses_target)


@pytest.mark.live_repo
def test_workflows_partition_main_push_native_release_builds() -> None:
  _, _, host_crate, _ = _read_live_host_metadata()
  workflows_dir = config.REPO_ROOT / ".github" / "workflows"
  main_push_native_release_workflows = [
    workflow_path.name
    for workflow_path in sorted(workflows_dir.glob("*.yaml"))
    for workflow_text in (workflow_path.read_text(encoding="utf-8"),)
    if any(ln.rstrip() == "  push:" for ln in workflow_text.splitlines())
    and "cargo build" in workflow_text
    and host_crate in workflow_text
    and "--release" in workflow_text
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
  for i in range(3):
    (tmp_path / f"f{i}.txt").write_text(f"{i}\n", encoding="utf-8")
    _commit_all(tmp_path, f"feat {i}")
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
  current_process = subprocess.CompletedProcess(
    args=[], returncode=0, stdout="demo_app 0.1.151\n", stderr=""
  )

  def fake_run(*_args: object, **_kwargs: object) -> subprocess.CompletedProcess[str]:
    return current_process

  monkeypatch.setattr(release.subprocess, "run", fake_run)
  release.verify_binary_version(Path("demo_app"), "0.1.151")

  current_process = subprocess.CompletedProcess(
    args=[], returncode=0, stdout="demo_app 0.1.0\n", stderr=""
  )
  with pytest.raises(RuntimeError, match=r"Expected 'demo_app 0\.1\.151'"):
    release.verify_binary_version(Path("demo_app"), "0.1.151")

  current_process = subprocess.CompletedProcess(args=[], returncode=2, stdout="", stderr="failed")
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

  def fake_subprojects(_root: Path = tmp_path) -> tuple[release.SubprojectTagPlan, ...]:
    return ()

  def fake_pages(_root: Path = tmp_path) -> release.PagesReleasePlan:
    return release.PagesReleasePlan(True, "0.1.151", "web/v0.1.151", "a" * 40, "web/v0.1.150")

  monkeypatch.setenv("GITHUB_OUTPUT", str(out_file))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(sum_file))
  monkeypatch.setattr(release, "compute_release_plan", fake_plan)
  monkeypatch.setattr(release, "compute_subproject_tag_plans", fake_subprojects)
  monkeypatch.setattr(release, "compute_pages_release_plan", fake_pages)
  assert release.run_cli(["plan"], out_stream=io.StringIO()) == 0
  output_text = out_file.read_text(encoding="utf-8")
  assert all(
    line in output_text
    for line in (
      "should_release=true\n",
      "previous_tag=v0.1.150\n",
      "should_deploy_pages=true\n",
      "pages_version=0.1.151\n",
      "pages_tag=web/v0.1.151\n",
    )
  )
  summary_text = sum_file.read_text(encoding="utf-8")
  assert all(
    snippet in summary_text
    for snippet in (
      "Releasing `v0.1.151`",
      "### Pages Deployment",
      "Deploying `web/v0.1.151`",
    )
  )

  (tmp_path / "LICENSE").write_text("MIT\n", encoding="utf-8")
  (tmp_path / "README.md").write_text("# Docs\n", encoding="utf-8")
  (tmp_path / "project.toml").write_text(
    '[release]\narchive_prefix = "demo_app"\nbinary_name = "demo_app"\n',
    encoding="utf-8",
  )
  release_dir = tmp_path / "target" / "release"
  release_dir.mkdir(parents=True)
  (release_dir / "demo_app.exe").write_bytes(b"MZ")
  (release_dir / "demo_app").write_bytes(b"ELF")
  dist_dir = tmp_path / "dist"
  verified: list[tuple[Path, str]] = []

  def record_verify(binary_path: Path, expected_version: str) -> None:
    verified.append((binary_path, expected_version))

  monkeypatch.setattr(config, "REPO_ROOT", tmp_path)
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
    (release_dir / "demo_app.exe", "0.1.151"),
    (release_dir / "demo_app", "0.1.151"),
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

  assert release.run_cli(["invalid"], error_stream=io.StringIO()) == 2
  assert (
    release.run_cli(["checksums", str(tmp_path / "empty_dist")], error_stream=io.StringIO()) == 1
  )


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


def _seed_scoped_release_repo(repo: Path) -> None:
  _init_repo(repo)
  _write_release_manifest(repo, "0.2.0")
  (repo / "Cargo.lock").write_text("# lock\n", encoding="utf-8")
  (repo / "LICENSE").write_text("MIT\n", encoding="utf-8")
  (repo / "tools" / "tarski").mkdir(parents=True)
  (repo / "tools" / "tarski" / "Cargo.toml").write_text(
    '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.1.0"\n',
    encoding="utf-8",
  )
  (repo / "tools" / "vscode-ext").mkdir(parents=True)
  (repo / "tools" / "vscode-ext" / "package.json").write_text(
    '{"name": "vscode-ext", "version": "0.1.0"}\n',
    encoding="utf-8",
  )
  (repo / "crates" / "core").mkdir(parents=True)
  (repo / "crates" / "core" / "lib.rs").write_text("pub fn v() {}\n", encoding="utf-8")
  (repo / "crates" / "server").mkdir(parents=True)
  (repo / "crates" / "server" / "main.rs").write_text("fn main() {}\n", encoding="utf-8")
  (repo / "web-ui").mkdir(parents=True)
  (repo / "web-ui" / "app.ts").write_text("export const x = 1;\n", encoding="utf-8")
  (repo / "web-ui" / "smoke_test.ts").write_text("export const s = 1;\n", encoding="utf-8")
  (repo / "docs").mkdir(parents=True)
  (repo / "docs" / "guide.md").write_text("# Guide\n", encoding="utf-8")
  (repo / "project.toml").write_text(
    "[[targets]]\n"
    "deps = []\n"
    'id = "core"\n'
    'paths = ["crates/core/**"]\n'
    'stratum = "s1"\n\n'
    "[[targets]]\n"
    "deps = []\n"
    'exclude_paths = ["web-ui/smoke_test.ts"]\n'
    'id = "ui"\n'
    'paths = ["web-ui/**"]\n'
    'stratum = "s1"\n\n'
    "[[targets]]\n"
    'artifact_deps = ["ui"]\n'
    'deps = ["core"]\n'
    'id = "server"\n'
    'paths = ["crates/server/**"]\n'
    'stratum = "s1"\n\n'
    "[release]\n"
    'archive_prefix = "demo_app"\n'
    'binary_name = "demo_app"\n'
    'trigger_paths = ["Cargo.lock", "Cargo.toml", "LICENSE"]\n'
    'trigger_targets = ["server"]\n\n'
    "[[release.subprojects]]\n"
    'id = "tarski"\n'
    'manifest_path = "tools/tarski/Cargo.toml"\n'
    'tag_prefix = "tarski/v"\n'
    'trigger_paths = ["tools/tarski/**"]\n\n'
    "[[release.subprojects]]\n"
    'id = "vscode-ext"\n'
    'manifest_path = "tools/vscode-ext/package.json"\n'
    'tag_prefix = "vscode-ext/v"\n'
    'trigger_paths = ["tools/vscode-ext/**"]\n',
    encoding="utf-8",
  )
  _commit_all(repo, "initial")
  _run_test_git(repo, "tag", "v0.2.0")


def test_scoped_release_gate_and_subproject_tag_plans(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  _seed_scoped_release_repo(tmp_path)

  # Initial subproject baseline tags are planned even while primary S1 has no changes.
  sub_initial = release.compute_subproject_tag_plans(tmp_path)
  assert [(s.id, s.should_tag, s.tag) for s in sub_initial] == [
    ("tarski", True, "tarski/v0.1.0"),
    ("vscode-ext", True, "vscode-ext/v0.1.0"),
  ]
  _run_test_git(tmp_path, "tag", "tarski/v0.1.0")
  _run_test_git(tmp_path, "tag", "vscode-ext/v0.1.0")

  # Editing docs, excluded smoke test, and tarski skips primary release and tags only tarski.
  (tmp_path / "docs" / "guide.md").write_text("# Guide v2\n", encoding="utf-8")
  (tmp_path / "web-ui" / "smoke_test.ts").write_text("export const s = 2;\n", encoding="utf-8")
  (tmp_path / "tools" / "tarski" / "lib.rs").write_text("pub fn lint() {}\n", encoding="utf-8")
  _commit_all(tmp_path, "s0 and docs only")

  skipped_primary = release.compute_release_plan(tmp_path)
  assert skipped_primary.should_release is False
  assert skipped_primary.tag == "v0.2.0"
  assert skipped_primary.skip_reason is not None

  subprojects_after_lint = release.compute_subproject_tag_plans(tmp_path)
  assert [(s.id, s.should_tag, s.tag) for s in subprojects_after_lint] == [
    ("tarski", True, "tarski/v0.1.1"),
    ("vscode-ext", False, "vscode-ext/v0.1.0"),
  ]
  _run_test_git(tmp_path, "tag", "tarski/v0.1.1")

  # Editing a transitive artifact_deps UI file triggers primary v0.2.1 without touching subprojects.
  (tmp_path / "web-ui" / "app.ts").write_text("export const x = 2;\n", encoding="utf-8")
  _commit_all(tmp_path, "update ui runtime")
  ui_release = release.compute_release_plan(tmp_path)
  assert ui_release.should_release is True
  assert ui_release.tag == "v0.2.1"
  subprojects_after_ui = release.compute_subproject_tag_plans(tmp_path)
  assert all(not subproject.should_tag for subproject in subprojects_after_ui)

  # Minor bump in subproject manifest resets patch to .0.
  (tmp_path / "tools" / "tarski" / "Cargo.toml").write_text(
    '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.2.0"\n',
    encoding="utf-8",
  )
  _commit_all(tmp_path, "bump tarski minor floor")
  subprojects_after_minor = release.compute_subproject_tag_plans(tmp_path)
  assert subprojects_after_minor[0].should_tag is True
  assert subprojects_after_minor[0].tag == "tarski/v0.2.0"

  # CLI plan writes both release and subproject outputs cleanly.
  gh_output = tmp_path / "gh_output.txt"
  gh_summary = tmp_path / "gh_summary.md"
  monkeypatch.setenv("GITHUB_OUTPUT", str(gh_output))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(gh_summary))
  monkeypatch.setattr(config, "REPO_ROOT", tmp_path)
  stdout = io.StringIO()
  assert release.run_cli(["plan"], out_stream=stdout, error_stream=io.StringIO()) == 0
  out_text = gh_output.read_text(encoding="utf-8")
  assert "should_release=true\n" in out_text
  assert "has_subproject_tags=true\n" in out_text
  assert "subproject_tags=tarski/v0.2.0\n" in out_text
  assert "### Subproject Tags" in gh_summary.read_text(encoding="utf-8")


def test_release_config_rejects_reserved_prefix_and_unknown_targets(tmp_path: Path) -> None:
  _init_repo(tmp_path)
  _write_release_manifest(tmp_path, "0.1.0")
  (tmp_path / "project.toml").write_text(
    '[release]\ntrigger_targets = ["missing-target"]\n',
    encoding="utf-8",
  )
  _commit_all(tmp_path, "bad trigger target")
  with pytest.raises(ValueError, match="unknown target"):
    release.compute_release_plan(tmp_path)

  (tmp_path / "tools").mkdir(parents=True)
  (tmp_path / "project.toml").write_text(
    "[release]\n"
    "[[release.subprojects]]\n"
    'id = "dup"\n'
    'manifest_path = "Cargo.toml"\n'
    'tag_prefix = "v"\n'
    'trigger_paths = ["tools/**"]\n',
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match="reserved subproject tag_prefix"):
    release.compute_subproject_tag_plans(tmp_path)

  (tmp_path / "project.toml").write_text(
    "[release]\n"
    "[release.pages]\n"
    'manifest_path = "Cargo.toml"\n'
    'tag_prefix = "shared/v"\n'
    'trigger_paths = ["tools/**"]\n'
    "[[release.subprojects]]\n"
    'id = "dup"\n'
    'manifest_path = "Cargo.toml"\n'
    'tag_prefix = "shared/v"\n'
    'trigger_paths = ["tools/**"]\n',
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match="Duplicate or reserved subproject tag_prefix"):
    release.compute_pages_release_plan(tmp_path)


def test_pages_release_planning_zero_tag_and_inline_tag_badges(tmp_path: Path) -> None:
  _init_repo(tmp_path)
  _write_release_manifest(tmp_path, "0.3.0")
  (tmp_path / "app").mkdir()
  (tmp_path / "web").mkdir()
  (tmp_path / "app" / "main.rs").write_text("fn main() {}\n", encoding="utf-8")
  (tmp_path / "web" / "main.ts").write_text("export const v = 1;\n", encoding="utf-8")
  (tmp_path / "project.toml").write_text(
    '[[targets]]\nid = "app"\nstratum = "s1"\npaths = ["app/**"]\n\n'
    '[[targets]]\nid = "ui-web"\nstratum = "s1"\npaths = ["web/**"]\n\n'
    '[release]\ntrigger_targets = ["app"]\n\n'
    '[release.pages]\nmanifest_path = "Cargo.toml"\ntag_prefix = "web/v"\n'
    'trigger_targets = ["ui-web"]\n',
    encoding="utf-8",
  )
  _commit_all(tmp_path, "initial")
  _run_test_git(tmp_path, "tag", "v0.3.0")

  # Initial zero-tag Pages deploy triggers web/v0.3.0 even though desktop v0.3.0 is already tagged.
  initial_pages = release.compute_pages_release_plan(tmp_path)
  assert initial_pages is not None
  assert initial_pages.should_deploy is True
  assert initial_pages.tag == "web/v0.3.0"
  _run_test_git(tmp_path, "tag", "web/v0.3.0")

  # Two consecutive web-only updates increment web/v0.3.1 and web/v0.3.2 without desktop releases.
  (tmp_path / "web" / "main.ts").write_text("export const v = 2;\n", encoding="utf-8")
  _commit_all(tmp_path, "Fix Safari worker header")
  pages_one = release.compute_pages_release_plan(tmp_path)
  assert pages_one is not None and pages_one.should_deploy and pages_one.tag == "web/v0.3.1"
  assert release.compute_release_plan(tmp_path).should_release is False
  _run_test_git(tmp_path, "tag", "web/v0.3.1")

  (tmp_path / "web" / "main.ts").write_text("export const v = 3;\n", encoding="utf-8")
  _commit_all(tmp_path, "Polish fallback status pill")
  pages_two = release.compute_pages_release_plan(tmp_path)
  assert pages_two is not None and pages_two.should_deploy and pages_two.tag == "web/v0.3.2"
  _run_test_git(tmp_path, "tag", "web/v0.3.2")

  # Next desktop change triggers v0.3.1, skips Pages, and annotates both web tags in release notes.
  (tmp_path / "app" / "main.rs").write_text("fn main() { /* v2 */ }\n", encoding="utf-8")
  _commit_all(tmp_path, "Update desktop host")
  desktop_plan = release.compute_release_plan(tmp_path)
  assert desktop_plan.should_release is True and desktop_plan.tag == "v0.3.1"
  pages_skip = release.compute_pages_release_plan(tmp_path)
  assert pages_skip is not None and pages_skip.should_deploy is False

  notes = release.render_release_notes(tag="v0.3.1", previous_tag="v0.3.0", repo_root=tmp_path)
  assert "- Fix Safari worker header (`web/v0.3.1`)" in notes
  assert "- Polish fallback status pill (`web/v0.3.2`)" in notes
  assert "- Update desktop host\n" in notes
