"""Unit tests for the repo-agnostic, cross-platform open_pr helper."""

import contextlib
import io
import os
import subprocess
import tempfile
import unittest
from collections.abc import Generator
from pathlib import Path
from unittest.mock import patch

import open_pr


def _git(repo: Path, *args: str) -> None:
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)  # noqa: S603, S607


@contextlib.contextmanager
def _isolated_git_setup(default_branch: str = "main", *, set_remote_head: bool = True) -> Generator[tuple[Path, Path]]:
  with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    empty_cfg = root / "empty.gitconfig"
    empty_cfg.write_text("", encoding="utf-8")
    clean_env = {key: val for key, val in os.environ.items() if not key.startswith("GIT_")}
    clean_env["GIT_CONFIG_GLOBAL"] = str(empty_cfg)
    clean_env["GIT_CONFIG_SYSTEM"] = str(empty_cfg)
    with patch.dict(os.environ, clean_env, clear=True):
      bare = root / "origin.git"
      work = root / "work"
      subprocess.run(  # noqa: S603
        ["git", "init", "--bare", "-b", default_branch, str(bare)],  # noqa: S607
        check=True,
        capture_output=True,
      )
      subprocess.run(  # noqa: S603
        ["git", "init", "-b", default_branch, str(work)],  # noqa: S607
        check=True,
        capture_output=True,
      )
      _git(work, "config", "user.email", "test@example.com")
      _git(work, "config", "user.name", "Test")
      _git(work, "remote", "add", "origin", str(bare))
      (work / "README.md").write_text("# Init\n", encoding="utf-8")
      _git(work, "add", "README.md")
      _git(work, "commit", "--no-gpg-sign", "-m", "Initial commit")
      _git(work, "push", "-u", "origin", default_branch)
      if set_remote_head:
        _git(work, "remote", "set-head", "origin", default_branch)
      yield work, bare


class TestOpenPr(unittest.TestCase):
  def test_parse_remote_url_supports_ssh_scp_https_port_443_and_rejects_local_paths(self) -> None:
    cases = [
      ("git@github.com:ExampleOrg/my-repo.git", open_pr.RepoRef("github.com", "ExampleOrg", "my-repo")),
      ("git@github.com:ExampleOrg/logit.git", open_pr.RepoRef("github.com", "ExampleOrg", "logit")),
      ("git@github.com-work:ExampleOrg/my-repo.git", open_pr.RepoRef("github.com", "ExampleOrg", "my-repo")),
      ("ssh://git@ssh.github.com:443/ExampleOrg/my-repo.git", open_pr.RepoRef("github.com", "ExampleOrg", "my-repo")),
      ("ssh://git@github.com:22/ExampleOrg/my-repo.git", open_pr.RepoRef("github.com", "ExampleOrg", "my-repo")),
      ("https://token:secret@github.com/ExampleOrg/my-repo.git/", open_pr.RepoRef("github.com", "ExampleOrg", "my-repo")),
      ("https://git.corp.example/team/project", open_pr.RepoRef("git.corp.example", "team", "project")),
    ]
    for raw_url, expected in cases:
      with self.subTest(raw_url=raw_url):
        self.assertEqual(open_pr.parse_remote_url(raw_url), expected)

    invalid_urls = (
      "",
      "/srv/local-repo",
      "C:/srv/local-repo",
      r"C:\srv\local-repo",
      "https://github.com/only-owner",
      "https://github.com/a/b/c",
      "git@github.com:..",
    )
    for invalid in invalid_urls:
      with self.subTest(invalid=invalid), self.assertRaises(ValueError):
        open_pr.parse_remote_url(invalid)

  def test_build_compare_url_encodes_slashes_unicode_and_guards_414_limit(self) -> None:
    ref = open_pr.RepoRef("github.com", "ExampleOrg", "fractal-explorer")
    url, included = open_pr.build_compare_url(
      ref,
      "release/1.0",
      "feat/zoom#2",
      "Fix zoom — precision",
      "## Summary\n- Verified `f64` bounds.",
    )
    self.assertTrue(included)
    self.assertTrue(url.startswith("https://github.com/ExampleOrg/fractal-explorer/compare/release/1.0...feat/zoom%232?"))
    self.assertIn("expand=1", url)
    self.assertIn("title=Fix%20zoom%20%E2%80%94%20precision", url)
    self.assertIn("body=%23%23%20Summary", url)

    oversized_body = "## Summary\n" + ("- Detailed verification line with `backticks` — and UTF-8.\n" * 200)
    short_url, short_included = open_pr.build_compare_url(ref, "main", "feat/big", "Big PR", oversized_body)
    self.assertFalse(short_included)
    self.assertLessEqual(len(short_url), open_pr.MAX_COMPARE_URL_LENGTH)
    self.assertIn("title=Big%20PR", short_url)
    self.assertNotIn("body=", short_url)

  def test_resolve_pr_context_rejects_main_detached_local_only_and_flag_injection(self) -> None:
    with _isolated_git_setup() as (work, bare):
      _git(work, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")

      with self.assertRaisesRegex(ValueError, "matches base branch 'main'"):
        open_pr.resolve_pr_context(work)

      _git(work, "switch", "--detach", "HEAD")
      with self.assertRaisesRegex(ValueError, "Detached HEAD"):
        open_pr.resolve_pr_context(work)

      _git(work, "switch", "-c", "feat/new-thing")
      with self.assertRaisesRegex(ValueError, "git push -u origin HEAD"):
        open_pr.resolve_pr_context(work)

      _git(work, "remote", "set-url", "origin", str(bare))
      _git(work, "push", "-u", "origin", "HEAD")
      _git(work, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")
      for bad_name in ("--evil", "a..b", ""):
        with self.assertRaises(ValueError):
          open_pr.resolve_pr_context(work, base_override=bad_name)

      ctx = open_pr.resolve_pr_context(work, base_override="release/2.0")
      self.assertEqual(ctx.base, "release/2.0")

  def test_resolve_pr_context_handles_unset_remote_head_across_default_branches(self) -> None:
    with _isolated_git_setup(default_branch="main", set_remote_head=False) as (work_main, _):
      _git(work_main, "switch", "-c", "feat/fallback-main")
      _git(work_main, "push", "-u", "origin", "HEAD")
      _git(work_main, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")
      self.assertEqual(open_pr.resolve_pr_context(work_main).base, "main")

    with _isolated_git_setup(default_branch="develop", set_remote_head=False) as (work_dev, _):
      _git(work_dev, "switch", "-c", "feat/custom-base")
      _git(work_dev, "push", "-u", "origin", "HEAD")
      _git(work_dev, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")
      self.assertIsNone(open_pr.resolve_pr_context(work_dev).base)

      body_file = work_dev.parent / "body.md"
      body_file.write_text("## Summary\n- Custom default branch.\n", encoding="utf-8")
      with patch.object(open_pr.shutil, "which", return_value=None), self.assertRaisesRegex(ValueError, "--base"):
        open_pr.run_open_pr("Title", body_file, repo_root=work_dev)

  def test_run_open_pr_url_fallback_oversized_body_and_utf_16_rejection(self) -> None:
    with _isolated_git_setup() as (work, bare):
      _git(work, "switch", "-c", "feat/pr-helper")
      (work / "README.md").write_text("# Updated\n", encoding="utf-8")
      _git(work, "commit", "-am", "Update readme", "--no-gpg-sign")
      _git(work, "push", "-u", "origin", "HEAD")
      _git(work, "remote", "set-url", "origin", "https://github.com/ExampleOrg/widget.git")
      self.assertTrue(bare.is_dir())

      body_file = work.parent / "pr_body.md"
      body_file.write_text("## Summary\n- Clean cross-platform helper.\n", encoding="utf-8")

      out = io.StringIO()
      err = io.StringIO()
      with patch.object(open_pr.shutil, "which", return_value=None):
        rc = open_pr.run_open_pr("Add PR helper", body_file, repo_root=work, streams=(out, err))
      self.assertEqual(rc, 0)
      self.assertEqual(err.getvalue(), "")
      self.assertIn("https://github.com/ExampleOrg/widget/compare/main...feat/pr-helper?", out.getvalue())

      body_file.write_text("## Summary\n" + ("- Long line — `code`\n" * 400), encoding="utf-8")
      out_long = io.StringIO()
      err_long = io.StringIO()
      with patch.object(open_pr.shutil, "which", return_value=None):
        self.assertEqual(open_pr.run_open_pr("Add PR helper", body_file, repo_root=work, streams=(out_long, err_long)), 0)
      self.assertIn("omitted 'body' query parameter", err_long.getvalue())
      self.assertNotIn("body=", out_long.getvalue())

      bad_encoding_file = work.parent / "bad_encoding.md"
      bad_encoding_file.write_bytes("## Summary\n".encode("utf-16"))
      with self.assertRaisesRegex(ValueError, "Unable to read UTF-8"):
        open_pr.run_open_pr("Add PR helper", bad_encoding_file, repo_root=work)

  def test_gh_cli_existing_same_repo_filter_and_created_pr_paths(self) -> None:
    with _isolated_git_setup() as (work, _bare):
      _git(work, "switch", "-c", "feat/gh-flow")
      (work / "README.md").write_text("# GH\n", encoding="utf-8")
      _git(work, "commit", "-am", "GH flow", "--no-gpg-sign")
      _git(work, "push", "-u", "origin", "HEAD")
      _git(work, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")

      body_file = work.parent / "body.md"
      body_file.write_text("## Summary\n- Test gh integration.\n", encoding="utf-8")
      recorded_list_args: list[tuple[str, ...]] = []

      def fake_existing_gh(_gh_bin: str, *args: str) -> subprocess.CompletedProcess[str]:
        if args[:2] == ("auth", "status"):
          return subprocess.CompletedProcess(["gh", *args], 0, "", "")
        recorded_list_args.append(args)
        return subprocess.CompletedProcess(["gh", *args], 0, "https://github.com/ExampleOrg/widget/pull/42\n", "")

      out = io.StringIO()
      with (
        patch.object(open_pr.shutil, "which", return_value="/usr/bin/gh"),
        patch.object(open_pr, "_run_gh", side_effect=fake_existing_gh),
      ):
        self.assertEqual(open_pr.run_open_pr("GH Flow", body_file, repo_root=work, streams=(out, io.StringIO())), 0)
      self.assertEqual(out.getvalue().strip(), "Existing open PR: https://github.com/ExampleOrg/widget/pull/42")
      self.assertIn("url,isCrossRepository", recorded_list_args[0])
      self.assertIn("isCrossRepository | not", recorded_list_args[0][-1])

      def fake_create_ok_gh(_gh_bin: str, *args: str) -> subprocess.CompletedProcess[str]:
        if args[:2] == ("pr", "create"):
          return subprocess.CompletedProcess(["gh", *args], 0, "https://github.com/ExampleOrg/widget/pull/43\n", "")
        return subprocess.CompletedProcess(["gh", *args], 0, "", "")

      out_ok = io.StringIO()
      with (
        patch.object(open_pr.shutil, "which", return_value="/usr/bin/gh"),
        patch.object(open_pr, "_run_gh", side_effect=fake_create_ok_gh),
      ):
        self.assertEqual(open_pr.run_open_pr("GH Flow", body_file, repo_root=work, streams=(out_ok, io.StringIO())), 0)
      self.assertEqual(out_ok.getvalue().strip(), "https://github.com/ExampleOrg/widget/pull/43")

  def test_gh_cli_unauthenticated_and_create_error_fall_back_to_compare_url(self) -> None:
    with _isolated_git_setup() as (work, _bare):
      _git(work, "switch", "-c", "feat/gh-fallback")
      (work / "README.md").write_text("# Fallback\n", encoding="utf-8")
      _git(work, "commit", "-am", "Fallback", "--no-gpg-sign")
      _git(work, "push", "-u", "origin", "HEAD")
      _git(work, "remote", "set-url", "origin", "git@github.com:ExampleOrg/widget.git")

      body_file = work.parent / "body.md"
      body_file.write_text("## Summary\n- Test fallback.\n", encoding="utf-8")

      unauthenticated = subprocess.CompletedProcess(["gh", "auth", "status"], 1, "", "not logged in")
      out_unauth = io.StringIO()
      with (
        patch.object(open_pr.shutil, "which", return_value="/usr/bin/gh"),
        patch.object(open_pr, "_run_gh", return_value=unauthenticated),
      ):
        self.assertEqual(open_pr.run_open_pr("GH Fallback", body_file, repo_root=work, streams=(out_unauth, io.StringIO())), 0)
      self.assertIn("https://github.com/ExampleOrg/widget/compare/main...feat/gh-fallback?", out_unauth.getvalue())

      def fake_create_fail_gh(_gh_bin: str, *args: str) -> subprocess.CompletedProcess[str]:
        if args[:2] == ("pr", "create"):
          return subprocess.CompletedProcess(["gh", *args], 1, "", "HTTP 403: Resource not accessible")
        return subprocess.CompletedProcess(["gh", *args], 0, "", "")

      out_fb = io.StringIO()
      err_fb = io.StringIO()
      with (
        patch.object(open_pr.shutil, "which", return_value="/usr/bin/gh"),
        patch.object(open_pr, "_run_gh", side_effect=fake_create_fail_gh),
      ):
        self.assertEqual(open_pr.run_open_pr("GH Fallback", body_file, repo_root=work, streams=(out_fb, err_fb)), 0)
      self.assertIn("falling back to pre-filled compare URL", err_fb.getvalue())
      self.assertIn("https://github.com/ExampleOrg/widget/compare/main...feat/gh-fallback?", out_fb.getvalue())

  def test_cli_main_uses_cwd_and_returns_nonzero_on_invalid_arguments(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      missing = Path(tmp) / "missing.md"
      with patch("sys.stderr", io.StringIO()) as err:
        rc = open_pr.main(["--title", "   ", "--body-file", str(missing)])
      self.assertEqual(rc, 1)
      self.assertIn("Error:", err.getvalue())
