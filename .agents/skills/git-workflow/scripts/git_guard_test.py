"""Unit and property tests for git_guard."""

import io
import json
import os
import subprocess
import tempfile
from pathlib import Path
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

import git_guard


REPO_ROOT = Path(__file__).resolve().parents[4]


def _git(repo: Path, *args: str) -> None:
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)


def _init_repo(root: Path, default_branch: str = "main") -> Path:
  work = root / "work"
  subprocess.run(["git", "init", "-b", default_branch, str(work)], check=True, capture_output=True)
  _git(work, "config", "user.email", "test@example.com")
  _git(work, "config", "user.name", "Test")
  (work / "README.md").write_text("# Init\n", encoding="utf-8")
  _git(work, "add", "README.md")
  _git(work, "commit", "--no-gpg-sign", "-m", "Initial commit")
  return work


def _decode_decision(raw_json: str) -> dict[str, str]:
  return cast("dict[str, str]", git_guard.decode_json_value(raw_json))


def test_fast_path_allows_non_git_commands_and_readonly_gh_queries(tmp_path: Path) -> None:
  for command in (
    "just check",
    "cargo nextest run --locked --workspace",
    "uv run --locked ruff check .agents/skills/git-workflow/scripts/open_pr.py",
    "uv run --locked pytest",
    "gh pr view 42",
    "gh pr checks",
    "gh pr list --state open",
    "gh release view v0.2.0",
    "gh release list",
    "gh auth status",
    "gh run list",
    "gh --version",
    "git push --dry-run origin HEAD",
    "git push -n origin HEAD",
    "git show HEAD@{1}",
    "git rev-parse v0.2.0^{commit}",
    "git log origin/main@{upstream}..HEAD",
  ):
    assert git_guard.evaluate_command(command, tmp_path).decision == "allow"
  assert git_guard._parse_command_statements("git show HEAD@{1} v0.2.0^{commit}") == [
    ["git", "show", "HEAD@{1}", "v0.2.0^{commit}"]
  ]


def test_blocks_commits_on_symbolic_main_across_cd_and_dash_c_transitions(tmp_path: Path) -> None:
  repo = _init_repo(tmp_path)
  sub = repo / "crates" / "core"
  sub.mkdir(parents=True)

  assert git_guard.evaluate_command('git commit -m "bad"', repo).decision == "deny"
  chained_main = 'git add -A; if ($LastExitCode -eq 0) { git commit -m "still on main" }'
  assert git_guard.evaluate_command(chained_main, repo).decision == "deny"
  file_checkout_main = 'git checkout README.md; git commit -m "file checkout stays on main"'
  assert git_guard.evaluate_command(file_checkout_main, repo).decision == "deny"
  escaped_backslash = r'echo "C:\temp\\"; git commit -m "after trailing escaped backslash"'
  assert git_guard.evaluate_command(escaped_backslash, repo).decision == "deny"

  assert (
    git_guard.evaluate_command(
      'git switch -c feat/first; cd crates/core; git commit -m "ok"', repo
    ).decision
    == "allow"
  )
  assert (
    git_guard.evaluate_command(
      'git switch -c feat/second; git -C crates/core commit -m "ok"', repo
    ).decision
    == "allow"
  )

  _git(repo, "switch", "-c", "feat/same-sha-as-main")
  assert (
    git_guard.evaluate_command('git commit -m "first commit on new branch"', repo).decision
    == "allow"
  )
  assert (
    git_guard.evaluate_command(
      'git switch main; cd crates/core; git commit -m "on main"', repo
    ).decision
    == "deny"
  )
  assert (
    git_guard.evaluate_command(
      'git -C ../.. switch main; git commit -m "parent main"', sub
    ).decision
    == "deny"
  )
  _git(repo, "switch", "main")
  assert (
    git_guard.evaluate_command('git -C../.. commit -m "attached -C flag on main"', sub).decision
    == "deny"
  )
  assert (
    git_guard.evaluate_command(
      'if true; then git commit -m "posix then on main"; fi', repo
    ).decision
    == "deny"
  )
  assert (
    git_guard.evaluate_command(
      '$sha = git commit -m "powershell var capture on main"', repo
    ).decision
    == "deny"
  )
  assert (
    git_guard.evaluate_command('g`it commit -m "backtick escape on main"', repo).decision == "deny"
  )
  assert (
    git_guard.evaluate_command("git `\r\ncommit -m 'crlf continuation on main'", repo).decision
    == "deny"
  )
  assert (
    git_guard.evaluate_command('try{git commit -m "attached try on main"}catch{}', repo).decision
    == "deny"
  )
  assert (
    git_guard.evaluate_command(
      'if ($true) {} else{git commit -m "attached else on main"}', repo
    ).decision
    == "deny"
  )


def test_blocks_dirty_branch_creation_while_allowing_stash_untracked_and_worktree(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = _init_repo(tmp_path)
  _git(repo, "switch", "-c", "feat/active")
  (repo / "untracked.txt").write_text("scratch\n", encoding="utf-8")
  assert git_guard.evaluate_command("git switch -c feat/from-untracked", repo).decision == "allow"

  (repo / "README.md").write_text("# Dirty tracked edit\n", encoding="utf-8")
  assert git_guard.evaluate_command("git switch -c feat/dirty", repo).decision == "deny"
  assert git_guard.evaluate_command("git switch -c123-dirty", repo).decision == "deny"
  assert git_guard.evaluate_command("git checkout -b feat/dirty", repo).decision == "deny"
  assert git_guard.evaluate_command("git checkout -b123-dirty", repo).decision == "deny"

  stashed = "git stash; if ($LastExitCode -eq 0) { git switch -c feat/clean-after-stash }"
  assert git_guard.evaluate_command(stashed, repo).decision == "allow"
  assert (
    git_guard.evaluate_command("git switch -c feat/discard --discard-changes", repo).decision
    == "allow"
  )

  wt_dir = repo.parent / "wt-next"
  _git(repo, "worktree", "add", "-b", "feat/wt", str(wt_dir))
  assert git_guard.read_symbolic_branch(wt_dir) == (wt_dir.resolve(), "feat/wt")
  assert git_guard.evaluate_command('git commit -m "worktree commit"', wt_dir).decision == "allow"

  failed_status = subprocess.CompletedProcess(["git", "status"], 128, "", "fatal: index error")
  monkeypatch.setattr(git_guard.subprocess, "run", lambda *_a, **_kw: failed_status)
  assert git_guard.evaluate_command("git switch -c feat/status-err", repo).decision == "force_ask"


def test_parentheses_escaped_backslashes_and_mutating_gh_verbs_trigger_force_ask(
  tmp_path: Path,
) -> None:
  repo = _init_repo(tmp_path)
  _git(repo, "switch", "-c", "feat/quotes")
  quoted_commit = 'git commit -m "Gate (git push); $(gh pr create) && open_pr.py { braces }"'
  assert git_guard.evaluate_command(quoted_commit, repo).decision == "allow"

  for gated in (
    "git push -u origin HEAD",
    "g`it push -u origin HEAD",
    "git `\r\npush origin HEAD",
    "1 | ForEach-Object -Process:{git push origin HEAD}",
    "{git push origin HEAD}",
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
    "gh api -X POST repos/ExampleOrg/demo-repo/pulls",
    "gh workflow run ci.yaml",
    "gh repo create demo --public",
    r'python -c "print(\"\\\")"; git push origin HEAD',
    'python .agents/skills/git-workflow/scripts/open_pr.py --title "T" --body-file body.md',
    "uv run python -m open_pr --title T --body-file b.md",
    (
      "uv run --locked python .agents/skills/git-workflow/scripts/open_pr.py "
      "--title T --body-file b.md"
    ),
    (
      "uv --directory . run --python 3.15 .agents/skills/git-workflow/scripts/open_pr.py "
      "--title T --body-file b.md"
    ),
  ):
    assert git_guard.evaluate_command(gated, repo).decision == "force_ask"

  _git(repo, "switch", "main")
  assert (
    git_guard.evaluate_command('git commit -m "on main"; git push origin main', repo).decision
    == "deny"
  )


@pytest.mark.live_repo
def test_run_hook_is_exception_total_after_stdin_and_live_hooks_json_executes_cleanly(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = _init_repo(tmp_path)
  payload = {
    "cwd": str(repo),
    "hookEventName": "PreToolUse",
    "toolCall": {
      "name": "run_command",
      "args": {"CommandLine": 'git commit -m "blocked on main \U0001f40d \u274c"'},
    },
  }
  out = io.StringIO()
  assert git_guard.run_hook(io.StringIO(json.dumps(payload)), out) == 0
  assert _decode_decision(out.getvalue())["decision"] == "deny"

  hooks_path = REPO_ROOT / ".agents" / "hooks.json"
  hooks_raw = cast(
    "dict[str, object]", git_guard.decode_json_value(hooks_path.read_text(encoding="utf-8"))
  )
  guard_config = cast("dict[str, object]", hooks_raw["git-hygiene-guard"])
  pre_list = cast("list[dict[str, object]]", guard_config["PreToolUse"])
  hook_entries = cast("list[dict[str, object]]", pre_list[0]["hooks"])
  command = str(hook_entries[0]["command"])

  shell_command = ["cmd", "/c", command] if os.name == "nt" else ["sh", "-c", command]
  process = subprocess.run(
    shell_command,
    cwd=str(hooks_path.parent),
    env={**os.environ, "PYTHONUTF8": "0"},
    input=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
    capture_output=True,
    check=False,
  )
  assert process.returncode == 0, process.stderr.decode("utf-8", errors="replace")
  assert _decode_decision(process.stdout.decode("utf-8"))["decision"] == "deny"

  def raise_os_error(_command: str, _cwd: Path) -> git_guard.GuardDecision:
    message = "simulated broken junction"
    raise OSError(message)

  monkeypatch.setattr(git_guard, "evaluate_command", raise_os_error)
  error_out = io.StringIO()
  assert git_guard.run_hook(io.StringIO(json.dumps(payload)), error_out) == 0
  assert _decode_decision(error_out.getvalue())["decision"] == "force_ask"


@pytest.mark.live_repo
def test_hooks_json_commands_invoke_pinned_python_3_15_via_uv_without_shell_chaining() -> None:
  hooks_path = REPO_ROOT / ".agents" / "hooks.json"
  hooks_raw = cast(
    "dict[str, object]", git_guard.decode_json_value(hooks_path.read_text(encoding="utf-8"))
  )
  commands: list[str] = []
  for guard_object in hooks_raw.values():
    guard_map = cast("dict[str, object]", guard_object)
    for event_list in guard_map.values():
      for matcher_entry in cast("list[dict[str, object]]", event_list):
        hooks = cast("list[dict[str, object]]", matcher_entry["hooks"])
        commands.extend(str(hook["command"]) for hook in hooks)
  assert len(commands) >= 2
  for command in commands:
    assert command.startswith("uv run --no-project --python 3.15 python -S ")
    assert "||" not in command
    assert "&&" not in command


_COMMAND_TOKENS = st.sampled_from(
  [
    "git",
    "gh",
    "open_pr.py",
    "cd",
    "push-location",
    "pop-location",
    "-C",
    "-c",
    "-b",
    "commit",
    "switch",
    "checkout",
    "push",
    "stash",
    "pr",
    "create",
    "release",
    ";",
    "&&",
    "||",
    '"',
    "'",
    "\\",
    "\x00",
    "-C\x00",
  ]
)
_ARBITRARY_COMMAND_STRATEGY = st.one_of(
  st.text(max_size=120),
  st.lists(st.one_of(_COMMAND_TOKENS, st.text(max_size=16)), min_size=1, max_size=14).map(" ".join),
)


@settings(max_examples=40)
@given(raw_command=_ARBITRARY_COMMAND_STRATEGY)
def test_command_parser_and_evaluator_are_exception_total_on_arbitrary_strings(
  raw_command: str,
) -> None:
  probe_cwd = Path(tempfile.gettempdir()) / "fe-non-repo-totality-probe"
  for candidate in (raw_command, "git -C \x00 status", "cd \x00; git commit -m nul"):
    verdict = git_guard.evaluate_command(candidate, probe_cwd)
    assert verdict.decision in {"allow", "deny", "force_ask"}
