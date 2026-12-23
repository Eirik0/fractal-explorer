"""Unit tests for open_pr."""

import io
import subprocess
from pathlib import Path

import pytest

import open_pr


def _git(repo: Path, *args: str) -> None:
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)


def _init_git_pair(
  root: Path, default_branch: str = "main", *, set_remote_head: bool = True
) -> tuple[Path, Path]:
  bare = root / f"origin-{default_branch}.git"
  work = root / f"work-{default_branch}"
  subprocess.run(
    ["git", "init", "--bare", "-b", default_branch, str(bare)], check=True, capture_output=True
  )
  subprocess.run(["git", "init", "-b", default_branch, str(work)], check=True, capture_output=True)
  _git(work, "config", "user.email", "test@example.com")
  _git(work, "config", "user.name", "Test")
  _git(work, "remote", "add", "origin", str(bare))
  (work / "README.md").write_text("# Init\n", encoding="utf-8")
  _git(work, "add", "README.md")
  _git(work, "commit", "--no-gpg-sign", "-m", "Initial commit")
  _git(work, "push", "-u", "origin", default_branch)
  if set_remote_head:
    _git(work, "remote", "set-head", "origin", default_branch)
  return work, bare


def test_parse_remote_url_supports_ssh_scp_https_and_rejects_local_paths() -> None:
  cases = [
    (
      "git@github.com:ExampleOrg/my-repo.git",
      open_pr.RepoRef("github.com", "ExampleOrg", "my-repo"),
    ),
    ("git@github.com:ExampleOrg/logit.git", open_pr.RepoRef("github.com", "ExampleOrg", "logit")),
    (
      "git@github.com-work:ExampleOrg/my-repo.git",
      open_pr.RepoRef("github.com", "ExampleOrg", "my-repo"),
    ),
    (
      "ssh://git@ssh.github.com:443/ExampleOrg/my-repo.git",
      open_pr.RepoRef("github.com", "ExampleOrg", "my-repo"),
    ),
    (
      "ssh://git@github.com:22/ExampleOrg/my-repo.git",
      open_pr.RepoRef("github.com", "ExampleOrg", "my-repo"),
    ),
    (
      "https://token:secret@github.com/ExampleOrg/my-repo.git/",
      open_pr.RepoRef("github.com", "ExampleOrg", "my-repo"),
    ),
    (
      "https://git.corp.example/team/project",
      open_pr.RepoRef("git.corp.example", "team", "project"),
    ),
  ]
  for raw_url, expected in cases:
    assert open_pr.parse_remote_url(raw_url) == expected

  for invalid in (
    "",
    "/local/repo",
    "C:/local/repo",
    r"C:\local\repo",
    "https://github.com/only-owner",
    "https://github.com/a/b/c",
    "git@github.com:..",
  ):
    with pytest.raises(ValueError):
      open_pr.parse_remote_url(invalid)


def test_build_compare_url_encodes_slashes_unicode_and_omits_body() -> None:
  ref = open_pr.RepoRef("github.com", "ExampleOrg", "demo-explorer")
  url = open_pr.build_compare_url(ref, "release/1.0", "feat/zoom#2", "Fix zoom — precision")
  assert url.startswith(
    "https://github.com/ExampleOrg/demo-explorer/compare/release/1.0...feat/zoom%232?"
  )
  assert "expand=1" in url
  assert "title=Fix%20zoom%20%E2%80%94%20precision" in url
  assert "body=" not in url


def test_resolve_pr_context_rejects_main_detached_local_only_and_flag_injection(
  tmp_path: Path,
) -> None:
  work, bare = _init_git_pair(tmp_path)
  _git(work, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")

  with pytest.raises(ValueError, match="matches base branch 'main'"):
    open_pr.resolve_pr_context(work)

  _git(work, "switch", "--detach", "HEAD")
  with pytest.raises(ValueError, match="Detached HEAD"):
    open_pr.resolve_pr_context(work)

  _git(work, "switch", "-c", "feat/new-thing")
  with pytest.raises(ValueError, match="git push -u origin HEAD"):
    open_pr.resolve_pr_context(work)

  _git(work, "remote", "set-url", "origin", str(bare))
  _git(work, "push", "-u", "origin", "HEAD")
  _git(work, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")
  for bad_name in ("--evil", "a..b", ""):
    with pytest.raises(ValueError):
      open_pr.resolve_pr_context(work, base_override=bad_name)

  assert open_pr.resolve_pr_context(work, base_override="release/2.0").base == "release/2.0"


def test_resolve_pr_context_handles_unset_remote_head_across_default_branches(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  work_main, _ = _init_git_pair(tmp_path, default_branch="main", set_remote_head=False)
  _git(work_main, "switch", "-c", "feat/fallback-main")
  _git(work_main, "push", "-u", "origin", "HEAD")
  _git(work_main, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")
  assert open_pr.resolve_pr_context(work_main).base == "main"

  work_dev, _ = _init_git_pair(tmp_path, default_branch="develop", set_remote_head=False)
  _git(work_dev, "switch", "-c", "feat/custom-base")
  _git(work_dev, "push", "-u", "origin", "HEAD")
  _git(work_dev, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")
  assert open_pr.resolve_pr_context(work_dev).base is None

  body_file = tmp_path / "body.md"
  body_file.write_text("## Summary\n- Custom default branch.\n", encoding="utf-8")
  original_try_resolve = open_pr.try_resolve_executable

  def fake_no_gh(name: str) -> str | None:
    return None if name == "gh" else original_try_resolve(name)

  monkeypatch.setattr(open_pr, "try_resolve_executable", fake_no_gh)
  with pytest.raises(ValueError, match="--base"):
    open_pr.run_open_pr("Title", body_file, repo_root=work_dev)


def test_run_open_pr_url_fallback_utf16_rejection_and_gh_flows(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  work, bare = _init_git_pair(tmp_path)
  _git(work, "switch", "-c", "feat/pr-helper")
  (work / "README.md").write_text("# Updated\n", encoding="utf-8")
  _git(work, "commit", "-am", "Update readme", "--no-gpg-sign")
  _git(work, "push", "-u", "origin", "HEAD")
  _git(work, "remote", "set-url", "origin", "https://github.com/ExampleOrg/widget.git")
  assert bare.is_dir()

  body_file = tmp_path / "pr_body.md"
  body_file.write_text("## Summary\n- Clean cross-platform helper.\n", encoding="utf-8")

  out = io.StringIO()
  error = io.StringIO()
  original_try_resolve = open_pr.try_resolve_executable

  def fake_no_gh(name: str) -> str | None:
    return None if name == "gh" else original_try_resolve(name)

  def fake_usr_bin_gh(name: str) -> str | None:
    return "/usr/bin/gh" if name == "gh" else original_try_resolve(name)

  monkeypatch.setattr(open_pr, "try_resolve_executable", fake_no_gh)
  assert open_pr.run_open_pr("Add PR helper", body_file, repo_root=work, streams=(out, error)) == 0
  assert "gh CLI not found" in error.getvalue()
  assert (
    out.getvalue().strip()
    == "https://github.com/ExampleOrg/widget/compare/main...feat/pr-helper?expand=1&title=Add%20PR%20helper"
  )

  bad_encoding_file = tmp_path / "bad_encoding.md"
  bad_encoding_file.write_bytes("## Summary\n".encode("utf-16"))
  with pytest.raises(ValueError, match="Unable to read UTF-8"):
    open_pr.run_open_pr("Add PR helper", bad_encoding_file, repo_root=work)

  recorded_list_args: list[tuple[str, ...]] = []

  def fake_existing_gh(_gh_bin: str, *args: str) -> subprocess.CompletedProcess[str]:
    if args[:2] == ("auth", "status"):
      return subprocess.CompletedProcess(["gh", *args], 0, "", "")
    recorded_list_args.append(args)
    return subprocess.CompletedProcess(
      ["gh", *args], 0, "https://github.com/ExampleOrg/widget/pull/42\n", ""
    )

  monkeypatch.setattr(open_pr, "try_resolve_executable", fake_usr_bin_gh)
  monkeypatch.setattr(open_pr, "_run_gh", fake_existing_gh)
  out_existing = io.StringIO()
  assert (
    open_pr.run_open_pr("GH Flow", body_file, repo_root=work, streams=(out_existing, io.StringIO()))
    == 0
  )
  assert (
    out_existing.getvalue().strip()
    == "Existing open PR: https://github.com/ExampleOrg/widget/pull/42"
  )
  assert "url,isCrossRepository" in recorded_list_args[0]

  def fake_create_ok_gh(_gh_bin: str, *args: str) -> subprocess.CompletedProcess[str]:
    if args[:2] == ("pr", "create"):
      return subprocess.CompletedProcess(
        ["gh", *args], 0, "https://github.com/ExampleOrg/widget/pull/43\n", ""
      )
    return subprocess.CompletedProcess(["gh", *args], 0, "", "")

  monkeypatch.setattr(open_pr, "_run_gh", fake_create_ok_gh)
  out_created = io.StringIO()
  assert (
    open_pr.run_open_pr("GH Flow", body_file, repo_root=work, streams=(out_created, io.StringIO()))
    == 0
  )
  assert out_created.getvalue().strip() == "https://github.com/ExampleOrg/widget/pull/43"

  unauthenticated = subprocess.CompletedProcess(["gh", "auth", "status"], 1, "", "not logged in")
  monkeypatch.setattr(open_pr, "_run_gh", lambda *_a: unauthenticated)
  out_unauthenticated = io.StringIO()
  error_unauthenticated = io.StringIO()
  assert (
    open_pr.run_open_pr(
      "GH Fallback",
      body_file,
      repo_root=work,
      streams=(out_unauthenticated, error_unauthenticated),
    )
    == 0
  )
  assert "gh CLI not authenticated for github.com" in error_unauthenticated.getvalue()
  assert "compare/main...feat/pr-helper?expand=1&title=" in out_unauthenticated.getvalue()


def test_cli_main_returns_expected_exit_codes(
  tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
  missing = tmp_path / "missing.md"
  error = io.StringIO()
  monkeypatch.setattr(open_pr.sys, "stderr", error)
  assert open_pr.main(["--title", "   ", "--body-file", str(missing)]) == 1
  assert "Error:" in error.getvalue()

  valid_body = tmp_path / "body.md"
  valid_body.write_text("## Summary\n- Ready.\n", encoding="utf-8")
  monkeypatch.setenv("PATH", "")
  no_git_error = io.StringIO()
  monkeypatch.setattr(open_pr.sys, "stderr", no_git_error)
  assert open_pr.main(["--title", "Valid Title", "--body-file", str(valid_body)]) == 1
  assert "git" in no_git_error.getvalue()

  with pytest.raises(SystemExit) as exc_info:
    open_pr.main(["--unknown-flag"])
  assert exc_info.value.code == 2
