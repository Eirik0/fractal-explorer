"""Unit tests for the cross-platform PreToolUse git-hygiene guardrail hook."""

import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from collections.abc import Generator
from pathlib import Path
from typing import cast
from unittest.mock import patch

import git_guard


REPO_ROOT = Path(__file__).resolve().parents[4]


def _git(repo: Path, *args: str) -> None:
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)  # noqa: S603, S607


@contextlib.contextmanager
def _isolated_repo(default_branch: str = "main") -> Generator[Path]:
  with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    empty_cfg = root / "empty.gitconfig"
    empty_cfg.write_text("", encoding="utf-8")
    clean_env = {key: val for key, val in os.environ.items() if not key.startswith("GIT_")}
    clean_env["GIT_CONFIG_GLOBAL"] = str(empty_cfg)
    clean_env["GIT_CONFIG_SYSTEM"] = str(empty_cfg)
    with patch.dict(os.environ, clean_env, clear=True):
      work = root / "work"
      subprocess.run(["git", "init", "-b", default_branch, str(work)], check=True, capture_output=True)  # noqa: S603, S607
      _git(work, "config", "user.email", "test@example.com")
      _git(work, "config", "user.name", "Test")
      (work / "README.md").write_text("# Init\n", encoding="utf-8")
      _git(work, "add", "README.md")
      _git(work, "commit", "--no-gpg-sign", "-m", "Initial commit")
      yield work


class TestGitGuard(unittest.TestCase):
  def test_fast_path_allows_non_git_commands_and_readonly_gh_queries(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      cwd = Path(tmp)
      for cmd in (
        "make check",
        "cargo test --workspace",
        "ruff check .agents/skills/git-workflow/scripts/open_pr.py",
        "python -m unittest discover -s .agents/skills/git-workflow/scripts -p 'test_*.py'",
        "gh pr view 42",
        "gh pr checks",
        "gh pr list --state open",
        "gh release view v0.2.0",
        "gh release list",
      ):
        with self.subTest(cmd=cmd):
          self.assertEqual(git_guard.evaluate_command(cmd, cwd).decision, "allow")

  def test_blocks_commits_on_symbolic_main_across_cd_and_dash_c_transitions(self) -> None:
    with _isolated_repo() as repo:
      sub = repo / "crates" / "core"
      sub.mkdir(parents=True)
      self.assertEqual(git_guard.evaluate_command('git commit -m "bad"', repo).decision, "deny")
      chained_main = 'git add -A; if ($LastExitCode -eq 0) { git commit -m "still on main" }'
      self.assertEqual(git_guard.evaluate_command(chained_main, repo).decision, "deny")
      file_checkout_main = 'git checkout README.md; git commit -m "file checkout stays on main"'
      self.assertEqual(git_guard.evaluate_command(file_checkout_main, repo).decision, "deny")

      escaped_backslash = r'echo "C:\temp\\"; git commit -m "after trailing escaped backslash"'
      self.assertEqual(git_guard.evaluate_command(escaped_backslash, repo).decision, "deny")

      switch_and_cd_commit = 'git switch -c feat/first; cd crates/core; git commit -m "ok"'
      self.assertEqual(git_guard.evaluate_command(switch_and_cd_commit, repo).decision, "allow")
      switch_and_dash_c = 'git switch -c feat/second; git -C crates/core commit -m "ok"'
      self.assertEqual(git_guard.evaluate_command(switch_and_dash_c, repo).decision, "allow")

      _git(repo, "switch", "-c", "feat/same-sha-as-main")
      self.assertEqual(git_guard.evaluate_command('git commit -m "first commit on new branch"', repo).decision, "allow")
      back_to_main_cd = 'git switch main; cd crates/core; git commit -m "switched back to main"'
      self.assertEqual(git_guard.evaluate_command(back_to_main_cd, repo).decision, "deny")
      dash_c_to_main = 'git -C ../.. switch main; git commit -m "switched parent worktree to main"'
      self.assertEqual(git_guard.evaluate_command(dash_c_to_main, sub).decision, "deny")
      _git(repo, "switch", "main")
      attached_c_main = 'git -C../.. commit -m "attached -C flag on main"'
      self.assertEqual(git_guard.evaluate_command(attached_c_main, sub).decision, "deny")
      posix_then_main = 'if true; then git commit -m "posix then on main"; fi'
      self.assertEqual(git_guard.evaluate_command(posix_then_main, repo).decision, "deny")
      ps_assign_main = '$sha = git commit -m "powershell var capture on main"'
      self.assertEqual(git_guard.evaluate_command(ps_assign_main, repo).decision, "deny")

  def test_blocks_dirty_branch_creation_while_allowing_stash_untracked_and_worktree(self) -> None:
    with _isolated_repo() as repo:
      _git(repo, "switch", "-c", "feat/active")
      (repo / "untracked.txt").write_text("scratch\n", encoding="utf-8")
      self.assertEqual(git_guard.evaluate_command("git switch -c feat/from-untracked", repo).decision, "allow")

      (repo / "README.md").write_text("# Dirty tracked edit\n", encoding="utf-8")
      self.assertEqual(git_guard.evaluate_command("git switch -c feat/dirty", repo).decision, "deny")
      self.assertEqual(git_guard.evaluate_command("git switch -c123-dirty", repo).decision, "deny")
      self.assertEqual(git_guard.evaluate_command("git checkout -b feat/dirty", repo).decision, "deny")
      self.assertEqual(git_guard.evaluate_command("git checkout -b123-dirty", repo).decision, "deny")

      stashed = "git stash; if ($LastExitCode -eq 0) { git switch -c feat/clean-after-stash }"
      self.assertEqual(git_guard.evaluate_command(stashed, repo).decision, "allow")
      self.assertEqual(git_guard.evaluate_command("git switch -c feat/discard --discard-changes", repo).decision, "allow")

      failed_status = subprocess.CompletedProcess(["git", "status"], 128, "", "fatal: index error")
      with patch.object(git_guard.subprocess, "run", return_value=failed_status):
        self.assertEqual(git_guard.evaluate_command("git switch -c feat/status-err", repo).decision, "force_ask")

      wt_dir = repo.parent / "wt-next"
      _git(repo, "worktree", "add", "-b", "feat/wt", str(wt_dir))
      self.assertEqual(git_guard.read_symbolic_branch(wt_dir), (wt_dir.resolve(), "feat/wt"))
      self.assertEqual(git_guard.evaluate_command('git commit -m "worktree commit"', wt_dir).decision, "allow")

  def test_parentheses_escaped_backslashes_and_mutating_gh_verbs_trigger_force_ask(self) -> None:
    with _isolated_repo() as repo:
      _git(repo, "switch", "-c", "feat/quotes")
      quoted_commit = 'git commit -m "Gate (git push); $(gh pr create) && open_pr.py { braces }"'
      self.assertEqual(git_guard.evaluate_command(quoted_commit, repo).decision, "allow")

      for gated in (
        "git push -u origin HEAD",
        "(git push origin HEAD)",
        '$url = (gh pr create --title "Ship feature")',
        '$url = gh pr create --title "Unparenthesized capture"',
        "$url=gh release create v0.2.0",
        "env GIT_SSH_COMMAND=ssh git push origin HEAD",
        "url=$(gh pr edit 12 --title 'Updated')",
        "gh pr close 12",
        "gh pr comment 12 --body 'note'",
        "AGY_ACCOUNT=work gh release create v0.2.0",
        "gh release delete v0.2.0 --yes",
        "gh release upload v0.2.0 dist.zip",
        r'python -c "print(\"\\\")"; git push origin HEAD',
        'python .agents/skills/git-workflow/scripts/open_pr.py --title "T" --body-file body.md',
        "uv run python -m open_pr --title T --body-file b.md",
        "uv run --locked python .agents/skills/git-workflow/scripts/open_pr.py --title T --body-file b.md",
        "uv --directory . run --python 3.15 .agents/skills/git-workflow/scripts/open_pr.py --title T --body-file b.md",
      ):
        with self.subTest(gated=gated):
          self.assertEqual(git_guard.evaluate_command(gated, repo).decision, "force_ask")

      _git(repo, "switch", "main")
      deny_wins = 'git commit -m "on main"; git push origin main'
      self.assertEqual(git_guard.evaluate_command(deny_wins, repo).decision, "deny")

  def test_run_hook_is_exception_total_after_stdin_and_live_hooks_json_executes_cleanly(self) -> None:
    with _isolated_repo() as repo:
      payload = {
        "cwd": str(repo),
        "hookEventName": "PreToolUse",
        "toolCall": {
          "name": "run_command",
          "args": {"CommandLine": 'git commit -m "blocked on main \U0001f40d \u274c"'},
        },
      }
      out = io.StringIO()
      rc = git_guard.run_hook(io.StringIO(json.dumps(payload)), out)
      self.assertEqual(rc, 0)
      self.assertEqual(cast("dict[str, str]", json.loads(out.getvalue()))["decision"], "deny")

      err_out = io.StringIO()
      with patch.object(git_guard, "evaluate_command", side_effect=OSError("simulated broken junction")):
        err_rc = git_guard.run_hook(io.StringIO(json.dumps(payload)), err_out)
      self.assertEqual(err_rc, 0)
      self.assertEqual(cast("dict[str, str]", json.loads(err_out.getvalue()))["decision"], "force_ask")

      hooks_path = REPO_ROOT / ".agents" / "hooks.json"
      hooks_raw = cast("dict[str, object]", json.loads(hooks_path.read_text(encoding="utf-8")))
      guard_cfg = cast("dict[str, object]", hooks_raw["git-hygiene-guard"])
      pre_list = cast("list[dict[str, object]]", guard_cfg["PreToolUse"])
      hook_entries = cast("list[dict[str, object]]", pre_list[0]["hooks"])
      command = str(hook_entries[0]["command"])

      shell_cmd = ["cmd", "/c", command] if os.name == "nt" else ["sh", "-c", command]
      env_cp1252 = {**os.environ, "PYTHONUTF8": "0"}
      proc = subprocess.run(  # noqa: S603
        shell_cmd,
        cwd=str(hooks_path.parent),
        env=env_cp1252,
        input=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        capture_output=True,
        check=False,
      )
      self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", errors="replace"))
      self.assertEqual(cast("dict[str, str]", json.loads(proc.stdout.decode("utf-8")))["decision"], "deny")
