"""Cross-platform PreToolUse git-hygiene guardrail for Antigravity run_command."""

import contextlib
import dataclasses
import json
import os
import shutil
import subprocess
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import TextIO, cast


PROTECTED_BRANCH = "main"
FAST_ALLOW_KEYWORDS = ("git", "gh", "open_pr")
STATEMENT_SEPARATORS = frozenset({";", "\n", "\r", "|", "&", "(", ")"})
GIT_REPO_ENV_VARS = frozenset(
  {
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_WORK_TREE",
  }
)

GIT_ARG_FLAGS = frozenset({"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env"})
SWITCH_CREATE_FLAGS = frozenset({"-c", "--create", "-C", "--force-create"})
CHECKOUT_CREATE_FLAGS = frozenset({"-b", "-B"})
DISCARD_FLAGS = frozenset({"-f", "--force", "--discard-changes"})
DETACH_FLAGS = frozenset({"-d", "--detach"})
HELP_FLAGS = frozenset({"-h", "--help"})
PUSH_DRY_RUN_FLAGS = frozenset({"-n", "--dry-run"})
STASH_CLEAN_ACTIONS = frozenset({"push", "save"})
CD_COMMANDS = frozenset({"cd", "chdir", "set-location", "sl", "push-location"})
PUSH_LOCATION_COMMANDS = frozenset({"push-location"})
POP_LOCATION_COMMANDS = frozenset({"pop-location"})
SHELL_PREFIX_KEYWORDS = frozenset(
  {"if", "then", "else", "elif", "while", "until", "do", "!", "env", "command", "exec"}
)

GH_ARG_FLAGS = frozenset({"-R", "--repo", "--hostname"})
GH_SAFE_FLAGS = frozenset({"-h", "--help", "--version"})
GH_READONLY_VERBS: dict[str, frozenset[str]] = {
  "auth": frozenset({"status"}),
  "issue": frozenset({"view", "list", "status"}),
  "pr": frozenset({"view", "list", "status", "checks", "diff"}),
  "release": frozenset({"view", "list", "download", "verify", "verify-asset"}),
  "repo": frozenset({"view", "list"}),
  "run": frozenset({"view", "list"}),
  "workflow": frozenset({"view", "list"}),
}
PYTHON_ARG_FLAGS = frozenset({"-W", "-X"})
UV_ARG_FLAGS = frozenset({"-p", "--python", "--directory", "--project", "--with", "--package"})

GIT_STATUS_TIMEOUT_SECONDS = 5
MIN_ATTACHED_C_FLAG_LEN = 3
MIN_GH_POSITIONALS = 2
MIN_PS_VAR_LEN = 2
SHORT_FLAG_LEN = 2
_PATH_IO_ERRORS = (OSError, ValueError)
_SUBPROCESS_ERRORS = (OSError, subprocess.SubprocessError)
_GIT_STATUS_ERRORS = (*_SUBPROCESS_ERRORS, ValueError)


@dataclasses.dataclass(frozen=True)
class GuardDecision:
  """Structured PreToolUse decision serialized to stdout JSON."""

  decision: str
  reason: str = ""

  def to_dict(self) -> dict[str, str]:
    """Convert decision into Antigravity PreToolUse JSON schema."""
    if self.reason:
      return {"decision": self.decision, "reason": self.reason}
    return {"decision": self.decision}


def run_hook(in_stream: TextIO | None = None, out_stream: TextIO | None = None) -> int:
  """Read PreToolUse JSON from stdin and write an exception-total GuardDecision JSON to stdout."""
  writer = out_stream if out_stream is not None else sys.stdout
  raw = ""
  decision = GuardDecision("allow")
  try:
    raw = _read_raw_stdin(in_stream).strip()
    if raw:
      parsed = decode_json_value(raw)
      if isinstance(parsed, Mapping):
        extracted = _extract_payload_inputs(cast("Mapping[str, object]", parsed))
        if extracted is not None:
          command_line, target_cwd = extracted
          decision = evaluate_command(command_line, target_cwd)
  except json.JSONDecodeError:
    decision = GuardDecision("allow")
  except Exception:
    lowered_raw = _strip_shell_escapes(raw.lower())
    if any(keyword in lowered_raw for keyword in FAST_ALLOW_KEYWORDS):
      decision = GuardDecision(
        "force_ask",
        "git_guard encountered an unexpected OS or path error while inspecting a git/gh command; "
        "confirm before running.",
      )

  serialized = f"{json.dumps(decision.to_dict(), ensure_ascii=True)}\n"
  with contextlib.suppress(OSError):
    writer.write(serialized)
    writer.flush()
  return 0


def decode_json_value(raw: str) -> object:
  """Decode JSON text at the standalone hook boundary without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def evaluate_command(command_line: str, cwd: Path) -> GuardDecision:
  """Evaluate a shell command string against local branch and remote mutation guardrails."""
  lowered = _strip_shell_escapes(command_line.lower())
  if not any(keyword in lowered for keyword in FAST_ALLOW_KEYWORDS):
    return GuardDecision("allow")

  state = _SimState(cwd=_safe_resolve(cwd))
  for raw_tokens in _parse_command_statements(command_line):
    tokens = _strip_env_prefix(raw_tokens)
    if not tokens:
      continue
    denied = _step_statement(state, _exe_basename(tokens[0]), tokens[1:])
    if denied is not None:
      return denied

  if state.force_ask_reasons:
    unique_reasons = list(dict.fromkeys(state.force_ask_reasons))
    return GuardDecision("force_ask", " ".join(unique_reasons))
  return GuardDecision("allow")


def read_symbolic_branch(start_dir: Path) -> tuple[Path | None, str | None]:
  """Locate enclosing Git repository root and active symbolic branch without spawning git."""
  resolved = _safe_resolve(start_dir)
  for candidate in (resolved, *resolved.parents):
    dot_git = candidate / ".git"
    if not _safe_exists(dot_git):
      continue
    git_dir = _resolve_git_dir(candidate, dot_git)
    branch: str | None = None
    if git_dir is not None:
      try:
        head_text = (git_dir / "HEAD").read_text(encoding="utf-8", errors="replace").strip()
      except _PATH_IO_ERRORS:
        head_text = ""
      if head_text.startswith("ref: refs/heads/"):
        branch = head_text.removeprefix("ref: refs/heads/")
    return candidate, branch
  return None, None


@dataclasses.dataclass
class _RepoSimState:
  branch: str | None
  tree_stashed: bool = False


@dataclasses.dataclass
class _SimState:
  cwd: Path
  dir_stack: list[Path] = dataclasses.field(default_factory=list[Path])
  repos: dict[Path, _RepoSimState] = dataclasses.field(default_factory=dict[Path, _RepoSimState])
  force_ask_reasons: list[str] = dataclasses.field(default_factory=list[str])


@dataclasses.dataclass
class _Lexer:
  statements: list[list[str]] = dataclasses.field(default_factory=list[list[str]])
  statement: list[str] = dataclasses.field(default_factory=list[str])
  buffer: list[str] = dataclasses.field(default_factory=list[str])
  started: bool = False
  token_brace_depth: int = 0

  def flush_statement(self) -> None:
    self.flush_token()
    if self.statement:
      self.statements.append(list(self.statement))
      self.statement.clear()

  def flush_token(self) -> None:
    if self.started:
      self.statement.append("".join(self.buffer))
      self.buffer.clear()
      self.started = False
    self.token_brace_depth = 0


def _read_raw_stdin(in_stream: TextIO | None) -> str:
  if in_stream is not None:
    return in_stream.read()
  return sys.stdin.buffer.read().decode("utf-8", errors="replace")


def _extract_payload_inputs(payload: Mapping[str, object]) -> tuple[str, Path] | None:
  tool_call = payload.get("toolCall")
  if not isinstance(tool_call, Mapping):
    return None
  tool_map = cast("Mapping[str, object]", tool_call)
  args_object = tool_map.get("args")
  if str(tool_map.get("name", "")) != "run_command" or not isinstance(args_object, Mapping):
    return None
  command_value = cast("Mapping[str, object]", args_object).get("CommandLine")
  if not isinstance(command_value, str) or not command_value.strip():
    return None
  return command_value, _resolve_payload_cwd(payload)


def _resolve_payload_cwd(payload: Mapping[str, object]) -> Path:
  raw_cwd = payload.get("cwd")
  if isinstance(raw_cwd, str) and raw_cwd.strip():
    return Path(raw_cwd)
  raw_workspaces = payload.get("workspacePaths")
  if isinstance(raw_workspaces, Sequence) and not isinstance(raw_workspaces, str):
    workspace_items = cast("Sequence[object]", raw_workspaces)
    if workspace_items and isinstance(workspace_items[0], str) and workspace_items[0].strip():
      return Path(workspace_items[0])
  return Path.cwd()


def _step_statement(state: _SimState, exe: str, rest: Sequence[str]) -> GuardDecision | None:
  if exe in POP_LOCATION_COMMANDS:
    if state.dir_stack:
      state.cwd = state.dir_stack.pop()
    return None
  if exe in CD_COMMANDS and rest:
    target_dir = _first_positional(rest)
    if target_dir is not None:
      if exe in PUSH_LOCATION_COMMANDS:
        state.dir_stack.append(state.cwd)
      state.cwd = _safe_resolve(state.cwd / target_dir)
    return None
  if exe == "git":
    return _evaluate_git_statement(state, rest)
  if exe == "gh":
    _evaluate_gh_statement(state, rest)
  elif _invokes_open_pr_script(exe, rest):
    state.force_ask_reasons.append(
      "open_pr.py opens a pull request and requires explicit per-turn user approval."
    )
  return None


def _evaluate_git_statement(state: _SimState, args: Sequence[str]) -> GuardDecision | None:
  command_cwd, subcommand, sub_args = _extract_git_subcommand(state.cwd, args)
  if not subcommand or any(token in HELP_FLAGS for token in sub_args):
    return None

  _repo_root, repo_state = _repo_state_for(state, command_cwd)
  decision: GuardDecision | None = None
  if subcommand == "commit":
    if repo_state is not None and repo_state.branch == PROTECTED_BRANCH:
      decision = GuardDecision(
        "deny",
        f"Direct git commit on protected branch '{PROTECTED_BRANCH}' is blocked; "
        "switch to a feature branch first.",
      )
  elif subcommand == "stash":
    action = _first_positional(sub_args) or "push"
    if action in STASH_CLEAN_ACTIONS and repo_state is not None:
      repo_state.tree_stashed = True
  elif subcommand in {"switch", "checkout"}:
    decision = _handle_branch_transition(state, command_cwd, subcommand, sub_args)
  elif subcommand == "push" and not any(token in PUSH_DRY_RUN_FLAGS for token in sub_args):
    state.force_ask_reasons.append(
      "git push mutates remote repository state and requires explicit per-turn user approval."
    )
  return decision


def _extract_git_subcommand(base_cwd: Path, args: Sequence[str]) -> tuple[Path, str, list[str]]:
  command_cwd = base_cwd
  i = 0
  while i < len(args):
    arg = args[i]
    if arg == "-C" and i + 1 < len(args):
      command_cwd = _safe_resolve(command_cwd / args[i + 1])
      i += 2
    elif arg.startswith("-C") and len(arg) >= MIN_ATTACHED_C_FLAG_LEN:
      command_cwd = _safe_resolve(command_cwd / arg[2:])
      i += 1
    elif arg in GIT_ARG_FLAGS and i + 1 < len(args):
      i += 2
    elif arg.startswith("-"):
      i += 1
    else:
      return command_cwd, arg.lower(), list(args[i + 1 :])
  return command_cwd, "", []


def _handle_branch_transition(
  state: _SimState,
  command_cwd: Path,
  subcommand: str,
  sub_args: Sequence[str],
) -> GuardDecision | None:
  repo_root, repo_state = _repo_state_for(state, command_cwd)
  pre_dash = list(sub_args[: sub_args.index("--")]) if "--" in sub_args else list(sub_args)
  create_flags = SWITCH_CREATE_FLAGS if subcommand == "switch" else CHECKOUT_CREATE_FLAGS
  created_branch = _find_flag_arg(pre_dash, create_flags)

  if created_branch is not None:
    discard = any(token in DISCARD_FLAGS for token in pre_dash)
    stashed = repo_state.tree_stashed if repo_state is not None else False
    if repo_root is not None and not discard and not stashed:
      dirty = _has_dirty_tracked_files(repo_root)
      if dirty is None:
        state.force_ask_reasons.append(
          "Unable to verify working-tree cleanliness via git status; confirm branch creation."
        )
      elif dirty:
        return GuardDecision(
          "deny",
          "Tracked files have uncommitted changes; commit, stash, or use git worktree before "
          "creating a new branch.",
        )
    if repo_state is not None:
      repo_state.branch = created_branch
    return None

  if any(token in DETACH_FLAGS for token in pre_dash):
    if repo_state is not None:
      repo_state.branch = None
    return None

  target = _first_positional(pre_dash)
  is_branch_switch = subcommand == "switch" or (
    "--" not in sub_args and target is not None and not _safe_exists(command_cwd / target)
  )
  if target is not None and repo_state is not None and is_branch_switch:
    repo_state.branch = target
  return None


def _repo_state_for(state: _SimState, target_cwd: Path) -> tuple[Path | None, _RepoSimState | None]:
  repo_root, disk_branch = read_symbolic_branch(target_cwd)
  if repo_root is None:
    return None, None
  existing = state.repos.get(repo_root)
  if existing is None:
    existing = _RepoSimState(branch=disk_branch)
    state.repos[repo_root] = existing
  return repo_root, existing


def _has_dirty_tracked_files(repo_dir: Path) -> bool | None:
  try:
    git_exe = _resolve_git_executable()
    if git_exe is None:
      return None
    run_env = (
      {
        key: value
        for key, value in os.environ.items()
        if key not in GIT_REPO_ENV_VARS and not (os.name == "nt" and value == "")
      }
      if (os.environ.keys() & GIT_REPO_ENV_VARS)
      else None
    )
    result = subprocess.run(
      [
        git_exe,
        "--no-optional-locks",
        "-C",
        str(repo_dir),
        "status",
        "--porcelain",
        "--untracked-files=no",
      ],
      env=run_env,
      check=False,
      capture_output=True,
      text=True,
      encoding="utf-8",
      errors="replace",
      timeout=GIT_STATUS_TIMEOUT_SECONDS,
    )
  except _GIT_STATUS_ERRORS:
    return None
  if result.returncode != 0:
    return None
  return bool(result.stdout.strip())


def _resolve_git_executable() -> str | None:
  try:
    cwd: Path | None = _safe_resolve(Path.cwd())
  except _PATH_IO_ERRORS:
    cwd = None
  for entry in os.environ.get("PATH", "").split(os.pathsep):
    cleaned = entry.strip('"') if os.name == "nt" else entry
    if not cleaned:
      continue
    dir_path = Path(cleaned)
    if not dir_path.is_absolute() or (cwd is not None and _safe_resolve(dir_path) == cwd):
      continue
    found = shutil.which(str(dir_path / "git"))
    if found is not None:
      return found
  return None


def _evaluate_gh_statement(state: _SimState, args: Sequence[str]) -> None:
  if any(token in GH_SAFE_FLAGS for token in args):
    return
  positionals: list[str] = []
  i = 0
  while i < len(args) and len(positionals) < MIN_GH_POSITIONALS:
    token = args[i]
    if token in GH_ARG_FLAGS and i + 1 < len(args):
      i += 2
    elif token.startswith("-"):
      i += 1
    else:
      positionals.append(token.lower())
      i += 1
  if not positionals:
    return
  noun = positionals[0]
  verb = positionals[1] if len(positionals) >= MIN_GH_POSITIONALS else ""
  allowed_verbs = GH_READONLY_VERBS.get(noun)
  if allowed_verbs is None or not verb or verb not in allowed_verbs:
    label = f"gh {noun} {verb}".strip()
    state.force_ask_reasons.append(
      f"{label} may mutate remote GitHub state and requires explicit per-turn user approval."
    )


def _invokes_open_pr_script(exe: str, args: Sequence[str]) -> bool:
  if exe in {"open_pr.py", "open_pr"}:
    return True
  if exe == "uv":
    run_start = _find_uv_run_start(args)
    return run_start is not None and _scan_python_args_for_open_pr(
      args, run_start, allow_uv_flags=True
    )
  if exe.startswith("python") or exe == "py":
    return _scan_python_args_for_open_pr(args, 0)
  return False


def _find_uv_run_start(args: Sequence[str]) -> int | None:
  i = 0
  while i < len(args):
    token = args[i]
    if token in UV_ARG_FLAGS and i + 1 < len(args):
      i += 2
    elif token.startswith("-"):
      i += 1
    else:
      return i + 1 if token.lower() == "run" else None
  return None


def _scan_python_args_for_open_pr(
  args: Sequence[str], start_index: int, *, allow_uv_flags: bool = False
) -> bool:
  index = start_index
  can_consume_python = allow_uv_flags
  while index < len(args):
    arg = args[index]
    if arg == "-c":
      return False
    if arg == "-m":
      mod_name = args[index + 1].lower() if index + 1 < len(args) else ""
      return mod_name == "open_pr" or mod_name.endswith(".open_pr")
    arg_flags = PYTHON_ARG_FLAGS | UV_ARG_FLAGS if can_consume_python else PYTHON_ARG_FLAGS
    if arg in arg_flags and index + 1 < len(args):
      index += 2
    elif arg.startswith("-"):
      index += 1
    elif can_consume_python and (
      _exe_basename(arg).startswith("python") or _exe_basename(arg) == "py"
    ):
      can_consume_python = False
      index += 1
    else:
      return Path(arg.replace("\\", "/")).name.lower() == "open_pr.py"
  return False


def _strip_shell_escapes(text: str) -> str:
  return text.replace("`", "").replace("^", "")


def _parse_command_statements(command_line: str) -> list[list[str]]:
  lex = _Lexer()
  quote: str | None = None
  i = 0

  while i < len(command_line):
    if quote is not None:
      i, quote = _consume_quoted_char(command_line, i, quote, lex.buffer)
    else:
      i, quote = _consume_unquoted_char(command_line, i, lex)

  lex.flush_statement()
  return lex.statements


def _consume_unquoted_char(text: str, index: int, lex: _Lexer) -> tuple[int, str | None]:
  char = text[index]
  if char == "#" and not lex.started:
    return _skip_comment_line(text, index), None
  if char in {"'", '"'}:
    lex.started = True
    return index + 1, char
  if char == "`":
    return _consume_unquoted_backtick(text, index, lex), None
  if char in {"{", "}"}:
    _consume_brace_char(char, lex)
  elif char in STATEMENT_SEPARATORS:
    lex.flush_statement()
  elif char.isspace():
    lex.flush_token()
  else:
    lex.started = True
    lex.buffer.append(char)
  return index + 1, None


def _consume_brace_char(char: str, lex: _Lexer) -> None:
  in_arg_brace = bool(lex.statement) and (
    lex.token_brace_depth > 0 or (bool(lex.buffer) and lex.buffer[-1] in {"@", "^", "/"})
  )
  if char == "{" and in_arg_brace:
    lex.token_brace_depth += 1
    lex.buffer.append(char)
  elif char == "}" and lex.token_brace_depth > 0:
    lex.token_brace_depth -= 1
    lex.buffer.append(char)
  else:
    lex.flush_statement()


def _consume_unquoted_backtick(text: str, index: int, lex: _Lexer) -> int:
  next_char = text[index + 1] if index + 1 < len(text) else ""
  if not next_char:
    return index + 1
  if next_char == "\r" and index + 2 < len(text) and text[index + 2] == "\n":
    lex.flush_token()
    return index + 3
  if next_char in {"\n", "\r"}:
    lex.flush_token()
    return index + 2
  lex.started = True
  lex.buffer.append(next_char)
  return index + 2


def _consume_quoted_char(
  text: str, index: int, quote: str, buffer: list[str]
) -> tuple[int, str | None]:
  char = text[index]
  next_char = text[index + 1] if index + 1 < len(text) else ""

  if quote == "'":
    if char == "'" and next_char == "'":
      buffer.append("'")
      return index + 2, quote
    if char == "'":
      return index + 1, None
  else:
    if (char == "`" and next_char in {'"', "`"}) or (char == "\\" and next_char in {'"', "\\"}):
      buffer.append(next_char)
      return index + 2, quote
    if char == '"':
      return index + 1, None

  buffer.append(char)
  return index + 1, quote


def _skip_comment_line(text: str, index: int) -> int:
  while index < len(text) and text[index] not in {"\n", "\r"}:
    index += 1
  return index


def _strip_env_prefix(tokens: Sequence[str]) -> list[str]:
  rem = list(tokens)
  while rem:
    head = rem[0]
    if head.lower() in SHELL_PREFIX_KEYWORDS or _is_env_assignment(head):
      rem = rem[1:]
      continue
    if _is_powershell_var(head) and len(rem) > 1 and rem[1] == "=":
      rem = rem[2:]
      continue
    lhs, separator, rhs = head.partition("=")
    if separator and _is_powershell_var(lhs):
      rem = [rhs, *rem[1:]] if rhs else rem[1:]
      continue
    break
  return rem


def _is_env_assignment(token: str) -> bool:
  key, separator, _ = token.partition("=")
  return bool(separator) and key.isascii() and key.isidentifier()


def _is_powershell_var(token: str) -> bool:
  if not token.startswith("$") or len(token) < MIN_PS_VAR_LEN:
    return False
  body = token[1:].replace(":", "_")
  return body.isascii() and body.isidentifier()


def _exe_basename(token: str) -> str:
  return Path(token.replace("\\", "/")).name.lower().removesuffix(".exe")


def _find_flag_arg(args: Sequence[str], flags: frozenset[str]) -> str | None:
  for i, token in enumerate(args):
    if token in flags and i + 1 < len(args):
      return args[i + 1]
    for flag in flags:
      if flag.startswith("--") and token.startswith(f"{flag}="):
        return token.partition("=")[2]
      if (
        len(flag) == SHORT_FLAG_LEN
        and not flag.startswith("--")
        and len(token) > SHORT_FLAG_LEN
        and token.startswith(flag)
      ):
        return token[SHORT_FLAG_LEN:]
  return None


def _first_positional(args: Sequence[str]) -> str | None:
  for arg in args:
    if arg == "--":
      return None
    if not arg.startswith("-"):
      return arg
  return None


def _resolve_git_dir(candidate: Path, dot_git: Path) -> Path | None:
  try:
    if dot_git.is_dir():
      return dot_git
    if not dot_git.is_file():
      return None
    pointer = dot_git.read_text(encoding="utf-8", errors="replace").strip()
  except _PATH_IO_ERRORS:
    return None
  if not pointer.startswith("gitdir:"):
    return None
  return _safe_resolve(candidate / pointer.removeprefix("gitdir:").strip())


def _safe_resolve(path: Path) -> Path:
  try:
    return path.resolve()
  except _PATH_IO_ERRORS:
    return path


def _safe_exists(path: Path) -> bool:
  try:
    return path.exists()
  except _PATH_IO_ERRORS:
    return False


if __name__ == "__main__":
  sys.exit(run_hook())
