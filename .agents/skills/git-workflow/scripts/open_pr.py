"""Create a GitHub pull request via gh CLI or emit a short compare URL."""

import argparse
import dataclasses
import os
import shutil
import subprocess
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import TextIO
from urllib.parse import quote, urlencode, urlsplit


DEFAULT_REMOTE = "origin"
EXPECTED_REPO_PARTS = 2
FALLBACK_BASE_BRANCHES = ("main", "master")
GH_TIMEOUT_SECONDS = 60.0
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
GIT_TIMEOUT_SECONDS = 30.0
WINDOWS_DRIVE_MIN_LEN = 3


@dataclasses.dataclass(frozen=True)
class RepoRef:
  """Parsed GitHub web host, repository owner, and repository name."""

  host: str
  owner: str
  repo: str

  @property
  def slug(self) -> str:
    """Return the host-qualified repository identifier accepted by gh --repo."""
    return f"{self.host}/{self.owner}/{self.repo}"


@dataclasses.dataclass(frozen=True)
class PrContext:
  """Resolved remote repository, optional verified base branch, and pushed head branch."""

  repo_ref: RepoRef
  base: str | None
  head: str


def _is_safe_git_name(value: str) -> bool:
  return bool(value) and all(ch.isascii() and (ch.isalnum() or ch in "_./-") for ch in value)


def _has_windows_drive_prefix(value: str) -> bool:
  return (
    len(value) >= WINDOWS_DRIVE_MIN_LEN
    and value[0].isascii()
    and value[0].isalpha()
    and value[1] == ":"
    and value[2] in ("/", "\\")
  )


def _parse_scp_remote(value: str) -> tuple[str, str] | None:
  left, sep, raw_path = value.partition(":")
  if (
    not sep
    or not left
    or not raw_path
    or "/" in left
    or any(ch.isspace() for ch in left)
    or any(ch in "\r\n" for ch in raw_path)
  ):
    return None
  if "@" not in left:
    return left, raw_path
  user, _, host = left.partition("@")
  return (host, raw_path) if user and host and "@" not in host else None


def _validate_git_name(value: str, label: str) -> str:
  cleaned = value.strip()
  if not cleaned or cleaned.startswith("-") or ".." in cleaned or not _is_safe_git_name(cleaned):
    msg = f"Invalid git {label}: '{value}'"
    raise ValueError(msg)
  return cleaned


def try_resolve_executable(name: str) -> str | None:
  """Resolve a bare executable basename from absolute PATH entries without dereferencing shims."""
  if not name or name in {".", ".."} or Path(name).name != name:
    return None
  try:
    cwd: Path | None = Path.cwd().resolve()
  except OSError:
    cwd = None
  for entry in os.environ.get("PATH", "").split(os.pathsep):
    cleaned = entry.strip('"') if os.name == "nt" else entry
    if not cleaned:
      continue
    dir_path = Path(cleaned)
    try:
      is_cwd = cwd is not None and dir_path.resolve() == cwd
    except OSError:
      is_cwd = False
    if dir_path.is_absolute() and not is_cwd:
      found = shutil.which(str(dir_path / name))
      if found is not None:
        return found
  return None


def _resolve_required_executable(name: str) -> str:
  resolved = try_resolve_executable(name)
  if resolved is None:
    msg = f"Required executable '{name}' was not found in absolute PATH directories"
    raise FileNotFoundError(msg)
  return resolved


def _run_git(repo_root: Path, *args: str) -> subprocess.CompletedProcess[str]:
  run_env = (
    {
      key: val
      for key, val in os.environ.items()
      if key not in GIT_REPO_ENV_VARS and not (os.name == "nt" and val == "")
    }
    if (os.environ.keys() & GIT_REPO_ENV_VARS)
    else None
  )
  return subprocess.run(
    [
      _resolve_required_executable("git"),
      "-C",
      str(repo_root),
      "-c",
      "core.quotePath=false",
      *args,
    ],
    env=run_env,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=GIT_TIMEOUT_SECONDS,
  )


def parse_remote_url(remote_url: str) -> RepoRef:
  """Extract host, owner, and repository name from an HTTPS, SSH, or SCP-style Git remote URL."""
  trimmed = remote_url.strip()
  if "://" in trimmed:
    parsed = urlsplit(trimmed)
    host = parsed.hostname or ""
    raw_path = parsed.path
  else:
    if "\\" in trimmed or _has_windows_drive_prefix(trimmed):
      msg = f"Local filesystem path is not a GitHub remote URL: '{remote_url}'"
      raise ValueError(msg)
    scp_parsed = _parse_scp_remote(trimmed)
    if scp_parsed is None:
      msg = f"Unsupported Git remote URL format: '{remote_url}'"
      raise ValueError(msg)
    host, raw_path = scp_parsed

  normalized_host = host.lower()
  if normalized_host == "ssh.github.com" or normalized_host.startswith("github.com-"):
    normalized_host = "github.com"

  cleaned_path = raw_path.strip("/").removesuffix(".git")
  parts = cleaned_path.split("/")

  if (
    not normalized_host
    or len(parts) != EXPECTED_REPO_PARTS
    or any(not part or part in {".", ".."} or any(ch.isspace() for ch in part) for part in parts)
  ):
    msg = f"Expected '<host>/<owner>/<repo>' in Git remote URL: '{remote_url}'"
    raise ValueError(msg)

  return RepoRef(host=normalized_host, owner=parts[0], repo=parts[1])


def _detect_remote_base(repo_root: Path, remote: str) -> str | None:
  sym_res = _run_git(
    repo_root,
    "symbolic-ref",
    "--quiet",
    "--short",
    "--end-of-options",
    f"refs/remotes/{remote}/HEAD",
  )
  sym_ref = sym_res.stdout.strip()
  prefix = f"{remote}/"
  if sym_res.returncode == 0 and sym_ref.startswith(prefix):
    return _validate_git_name(sym_ref.removeprefix(prefix), "remote default branch")

  for candidate in FALLBACK_BASE_BRANCHES:
    if (
      _run_git(
        repo_root,
        "rev-parse",
        "--verify",
        "--quiet",
        "--end-of-options",
        f"refs/remotes/{remote}/{candidate}",
      ).returncode
      == 0
    ):
      return candidate
  return None


def resolve_pr_context(
  repo_root: Path,
  base_override: str | None = None,
) -> PrContext:
  """Resolve origin metadata, base/head branches, and verify HEAD is pushed to origin."""
  remote_res = _run_git(repo_root, "remote", "get-url", DEFAULT_REMOTE)
  if remote_res.returncode != 0:
    msg = f"Unable to read URL for Git remote '{DEFAULT_REMOTE}'"
    raise ValueError(msg)
  repo_ref = parse_remote_url(remote_res.stdout)

  head_res = _run_git(repo_root, "symbolic-ref", "--quiet", "--short", "--end-of-options", "HEAD")
  raw_head = head_res.stdout.strip()
  if head_res.returncode != 0 or not raw_head:
    msg = "Detached HEAD; switch to a feature branch before opening a pull request"
    raise ValueError(msg)
  head = _validate_git_name(raw_head, "HEAD branch")

  base = (
    _validate_git_name(base_override, "base branch")
    if base_override is not None
    else _detect_remote_base(repo_root, DEFAULT_REMOTE)
  )
  if base is not None and head == base:
    msg = f"Current branch '{head}' matches base branch '{base}'; switch to a feature branch first"
    raise ValueError(msg)

  local_sha = _run_git(
    repo_root, "rev-parse", "--verify", "--end-of-options", "HEAD"
  ).stdout.strip()
  remote_ref = _run_git(
    repo_root,
    "rev-parse",
    "--verify",
    "--quiet",
    "--end-of-options",
    f"refs/remotes/{DEFAULT_REMOTE}/{head}",
  )
  remote_sha = remote_ref.stdout.strip()
  if remote_ref.returncode != 0 or remote_sha != local_sha:
    msg = (
      f"Branch '{head}' is not synced with '{DEFAULT_REMOTE}/{head}'; "
      f"run 'git push -u {DEFAULT_REMOTE} HEAD' first"
    )
    raise ValueError(msg)

  return PrContext(repo_ref=repo_ref, base=base, head=head)


def build_compare_url(repo_ref: RepoRef, base: str, head: str, title: str) -> str:
  """Build a short GitHub compare URL pre-filling only expand and title."""
  endpoint = (
    f"https://{repo_ref.host}/{quote(repo_ref.owner, safe='')}/{quote(repo_ref.repo, safe='')}"
    f"/compare/{quote(base, safe='/')}...{quote(head, safe='/')}"
  )
  query = urlencode({"expand": "1", "title": title}, quote_via=quote)
  return f"{endpoint}?{query}"


def _run_gh(gh_bin: str, *args: str) -> subprocess.CompletedProcess[str]:
  return subprocess.run(
    [gh_bin, *args],
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=GH_TIMEOUT_SECONDS,
  )


def _try_gh_cli(context: PrContext, title: str, body_file: Path, stderr: TextIO) -> str | None:
  gh_bin = try_resolve_executable("gh")
  if gh_bin is None:
    stderr.write("gh CLI not found; falling back to compare URL (paste PR body manually).\n")
    return None

  if _run_gh(gh_bin, "auth", "status", "--hostname", context.repo_ref.host).returncode != 0:
    stderr.write(
      f"gh CLI not authenticated for {context.repo_ref.host}; "
      "falling back to compare URL (paste PR body manually).\n"
    )
    return None

  base_args = ("--base", context.base) if context.base is not None else ()
  existing = _run_gh(
    gh_bin,
    "pr",
    "list",
    "--repo",
    context.repo_ref.slug,
    "--head",
    context.head,
    *base_args,
    "--state",
    "open",
    "--json",
    "url,isCrossRepository",
    "--jq",
    "[.[] | select(.isCrossRepository | not)][0].url // empty",
  )
  existing_url = existing.stdout.strip()
  if existing.returncode == 0 and existing_url.startswith(("https://", "http://")):
    return f"Existing open PR: {existing_url}"

  created = _run_gh(
    gh_bin,
    "pr",
    "create",
    "--repo",
    context.repo_ref.slug,
    *base_args,
    "--head",
    context.head,
    "--title",
    title,
    "--body-file",
    str(body_file),
  )
  if created.returncode == 0:
    return created.stdout.strip()

  detail = created.stderr.strip() or "unknown gh error"
  stderr.write(
    f"gh pr create failed ({detail}); falling back to compare URL (paste PR body manually).\n"
  )
  return None


def _read_body_file(body_file: Path) -> str:
  try:
    raw = body_file.read_text(encoding="utf-8")
  except (OSError, UnicodeDecodeError) as exc:
    msg = f"Unable to read UTF-8 pull request --body-file '{body_file}': {exc}"
    raise ValueError(msg) from exc
  body = raw.strip()
  if not body:
    msg = f"Pull request --body-file is empty: '{body_file}'"
    raise ValueError(msg)
  return body


def run_open_pr(
  title: str,
  body_file: Path,
  *,
  base_override: str | None = None,
  repo_root: Path | None = None,
  streams: tuple[TextIO, TextIO] | None = None,
) -> int:
  """Validate inputs, create a pull request via gh when available, or print a compare URL."""
  out_stream, err_stream = streams if streams is not None else (sys.stdout, sys.stderr)
  cleaned_title = title.strip()
  if not cleaned_title:
    msg = "Pull request --title must not be empty"
    raise ValueError(msg)
  _read_body_file(body_file)

  effective_root = repo_root if repo_root is not None else Path.cwd()
  context = resolve_pr_context(effective_root, base_override=base_override)
  gh_result = _try_gh_cli(context, cleaned_title, body_file, err_stream)
  if gh_result is not None:
    out_stream.write(f"{gh_result}\n")
    return 0

  if context.base is None:
    msg = (
      "Unable to determine remote default branch; "
      "run 'git remote set-head origin --auto' or pass '--base <branch>'"
    )
    raise ValueError(msg)

  url = build_compare_url(context.repo_ref, context.base, context.head, cleaned_title)
  out_stream.write(f"{url}\n")
  return 0


class _OpenPrArgs(argparse.Namespace):
  title: str = ""
  body_file: Path = Path()
  base: str | None = None


def _build_parser() -> argparse.ArgumentParser:
  parser = argparse.ArgumentParser(description=__doc__)
  _ = parser.add_argument("--title", required=True, help="Concise pull request title.")
  _ = parser.add_argument(
    "--body-file",
    required=True,
    type=Path,
    help="UTF-8 Markdown file containing the PR description.",
  )
  _ = parser.add_argument(
    "--base", default=None, help="Optional target base branch (defaults to remote HEAD)."
  )
  return parser


def main(argv: Sequence[str] | None = None) -> int:
  """CLI entrypoint for opening or linking a GitHub pull request."""
  args = _build_parser().parse_args(argv, namespace=_OpenPrArgs())
  try:
    return run_open_pr(args.title, args.body_file, base_override=args.base)
  except (OSError, ValueError) as exc:
    sys.stderr.write(f"Error: {exc}\n")
    return 1


if __name__ == "__main__":
  sys.exit(main())
