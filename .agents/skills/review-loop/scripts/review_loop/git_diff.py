"""Git diff collection, status parsing, S0 repo_lint binary handoff, and prompt budget packing."""

import dataclasses
import os
import subprocess
from collections.abc import Sequence
from pathlib import Path

from tools.ci.git_cli import (
  GIT_COMMAND_TIMEOUT_SECONDS,
  GIT_REPO_ENV_VARS,
  git_check_output,
  resolve_executable,
  run_git as run_git_process,
)


SKILL_DIR = Path(__file__).resolve().parents[2]
DEFAULT_REPO_ROOT = SKILL_DIR.parents[2]

MAX_INLINE_DIFF_CHARS = 65_000
MAX_UNTRACKED_FILE_BYTES = 100_000
BINARY_PROBE_BYTES = 8_192
REPO_LINT_BUILD_TIMEOUT_SECONDS = 120
REPO_LINT_DIGEST_TIMEOUT_SECONDS = 60

LOCKFILE_NAMES = frozenset({"Cargo.lock", "mise.lock", "package-lock.json", "uv.lock"})
SAFE_BASE_REF_SYMBOLS = frozenset("_.~^/@{}-")
DIFF_GIT_HEADER_PREFIX = "diff --git "
DIFF_SRC_HEADER_PREFIX = "diff --git a/"


@dataclasses.dataclass(frozen=True)
class ResolvedBase:
  """Resolved git diff target, worktree-target flag, endpoint revisions, and commit summary."""

  diff_target: str
  targets_worktree: bool
  commit_subjects: tuple[str, ...] = ()
  commit_range: str = ""
  base_rev: str = ""
  target_rev: str = ""


@dataclasses.dataclass(frozen=True)
class DiffBundle:
  """Collected changed file paths, human-readable labels, packed diff text, and branch metadata."""

  changed_files: list[str]
  file_labels: list[str]
  inline_diff: str
  omitted_files: list[str]
  targets_worktree: bool = True
  commit_subjects: tuple[str, ...] = ()
  diff_target: str = ""
  commit_range: str = ""
  base_rev: str = ""
  target_rev: str = ""
  file_chunks: tuple[tuple[str, str], ...] = ()


def run_repo_lint_digest(request_json: str, *, repo_root: Path = DEFAULT_REPO_ROOT) -> str:
  """Execute Stratum S0 repo_lint digest extraction via stdin with a bounded timeout."""
  binary = resolve_repo_lint_binary(repo_root)
  completed = subprocess.run(
    [str(binary), "--root", str(repo_root), "digest"],
    input=request_json,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=REPO_LINT_DIGEST_TIMEOUT_SECONDS,
  )
  if completed.returncode != 0:
    detail = completed.stderr.strip() or completed.stdout.strip()
    suffix = f": {detail}" if detail else ""
    msg = f"repo_lint digest failed with exit code {completed.returncode}{suffix}"
    raise RuntimeError(msg)
  return completed.stdout


def resolve_repo_lint_binary(repo_root: Path = DEFAULT_REPO_ROOT) -> Path:
  """Resolve prebuilt REPO_LINT_BIN (fail-fast) or reuse/build warm local debug repo_lint."""
  effective_root = (
    repo_root if (repo_root / "tools" / "repo_lint" / "Cargo.toml").is_file() else DEFAULT_REPO_ROOT
  )
  raw_override = os.environ.get("REPO_LINT_BIN", "").strip()
  if raw_override:
    return _resolve_override_binary(raw_override, repo_root, effective_root)

  lint_dir = effective_root / "tools" / "repo_lint"
  exe_name = "repo_lint.exe" if os.name == "nt" else "repo_lint"
  raw_target_dir = os.environ.get("CARGO_TARGET_DIR", "").strip()
  target_root = Path(raw_target_dir) if raw_target_dir else lint_dir / "target"
  if not target_root.is_absolute():
    target_root = effective_root / target_root
  compiled = target_root / "debug" / exe_name

  crates_dir = lint_dir / "crates"
  if (crates_dir / "repo_lint").is_dir():
    source_roots = [
      d for d in (crates_dir / "repo_lint", crates_dir / "repo_lint_core") if d.is_dir()
    ]
  else:
    source_roots = [d for d in (crates_dir, lint_dir / "src") if d.is_dir()]
  rs_sources = [
    p
    for root in source_roots
    for p in root.rglob("*.rs")
    if not is_test_path(p.relative_to(lint_dir).as_posix())
  ]
  crate_manifests = [p for root in source_roots for p in root.rglob("Cargo.toml")]
  sources = [lint_dir / "Cargo.toml", lint_dir / "Cargo.lock", *crate_manifests, *rs_sources]
  newest_src = max((p.stat().st_mtime for p in sources if p.is_file()), default=0.0)
  if compiled.is_file() and compiled.stat().st_mtime >= newest_src:
    return compiled

  build = subprocess.run(
    [
      resolve_executable("cargo"),
      "build",
      "--quiet",
      "--locked",
      "--manifest-path",
      str(lint_dir / "Cargo.toml"),
      "--bin",
      "repo_lint",
    ],
    cwd=effective_root,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=REPO_LINT_BUILD_TIMEOUT_SECONDS,
  )
  if build.returncode != 0:
    detail = build.stderr.strip() or build.stdout.strip()
    suffix = f": {detail}" if detail else ""
    msg = f"cargo build for repo_lint failed with exit code {build.returncode}{suffix}"
    raise RuntimeError(msg)
  if not compiled.is_file():
    msg = f"cargo build completed without producing {compiled}"
    raise FileNotFoundError(msg)
  return compiled


def collect_changes(base: str, repo_root: Path = DEFAULT_REPO_ROOT) -> DiffBundle:
  """Collect tracked and untracked changes against base within the inline diff budget."""
  resolved = resolve_base(repo_root, base)
  changed_files, file_labels = _parse_name_status_nul(repo_root, resolved.diff_target)
  known_paths = sorted(changed_files, key=len, reverse=True)
  raw_diff = run_git(
    repo_root,
    "diff",
    "-M",
    "--no-ext-diff",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--unified=3",
    "--end-of-options",
    resolved.diff_target,
  )

  per_file_chunks: list[tuple[str, str]] = []
  omitted_files: list[str] = []
  for raw_chunk in _split_diff_chunks(raw_diff):
    chunk = raw_chunk.strip()
    if not chunk:
      continue
    rel_path = _extract_chunk_path(chunk, known_paths)
    if Path(rel_path).name not in LOCKFILE_NAMES:
      per_file_chunks.append((rel_path, chunk))

  if resolved.targets_worktree:
    _collect_untracked(repo_root, changed_files, file_labels, per_file_chunks, omitted_files)

  sorted_chunks = sorted(per_file_chunks, key=_diff_sort_key)
  inline_parts: list[str] = []
  used_chars = 0
  for rel_path, chunk in sorted_chunks:
    addition = len(chunk) + 2
    if used_chars + addition <= MAX_INLINE_DIFF_CHARS:
      inline_parts.append(chunk)
      used_chars += addition
    elif rel_path and rel_path not in omitted_files and _is_readable_text_file(repo_root, rel_path):
      omitted_files.append(rel_path)

  return DiffBundle(
    changed_files=changed_files,
    file_labels=file_labels,
    inline_diff="\n\n".join(inline_parts),
    omitted_files=omitted_files,
    targets_worktree=resolved.targets_worktree,
    commit_subjects=resolved.commit_subjects,
    diff_target=resolved.diff_target,
    commit_range=resolved.commit_range,
    base_rev=resolved.base_rev,
    target_rev=resolved.target_rev,
    file_chunks=tuple(sorted_chunks),
  )


def resolve_base(repo_root: Path, base: str) -> ResolvedBase:
  """Validate base and resolve its effective git diff target and commit chain."""
  if not base or base.startswith("-") or not _is_safe_base_ref(base):
    msg = f"Invalid git base revision '{base}'"
    raise ValueError(msg)

  if base.endswith("..."):
    upstream = base.removesuffix("...")
    if not upstream or ".." in upstream:
      msg = f"Invalid git base revision '{base}'"
      raise ValueError(msg)
    _verify_commit(repo_root, upstream, base)
    _verify_commit(repo_root, "HEAD", base)
    merge_base = run_git(repo_root, "merge-base", "--end-of-options", upstream, "HEAD").strip()
    commit_range = f"{merge_base}..HEAD"
    return ResolvedBase(
      diff_target=merge_base,
      targets_worktree=True,
      commit_subjects=_commit_subjects(repo_root, commit_range),
      commit_range=commit_range,
      base_rev=merge_base,
    )

  if ".." in base:
    sep = "..." if "..." in base else ".."
    left, _, right = base.partition(sep)
    if not left or not right or ".." in left or ".." in right:
      msg = f"Invalid git base revision '{base}'"
      raise ValueError(msg)
    left_sha = _verify_commit(repo_root, left, base)
    right_sha = _verify_commit(repo_root, right, base)
    eff_base = (
      run_git(repo_root, "merge-base", "--end-of-options", left_sha, right_sha).strip()
      if sep == "..."
      else left_sha
    )
    commit_range = f"{eff_base}..{right_sha}"
    return ResolvedBase(
      diff_target=base,
      targets_worktree=False,
      commit_subjects=_commit_subjects(repo_root, commit_range),
      commit_range=commit_range,
      base_rev=eff_base,
      target_rev=right_sha,
    )

  base_sha = _verify_commit(repo_root, base, base)
  return ResolvedBase(diff_target=base, targets_worktree=True, base_rev=base_sha)


def read_target_blob(bundle: DiffBundle, repo_root: Path, rel_path: str) -> bytes | None:
  """Read target file bytes from the live worktree or committed target_rev on range reviews."""
  if bundle.targets_worktree:
    full = repo_root / rel_path
    return full.read_bytes() if full.is_file() else None
  if not bundle.target_rev:
    return None
  return _read_git_blob(repo_root, bundle.target_rev, rel_path)


def read_base_blob(bundle: DiffBundle, repo_root: Path, rel_path: str) -> bytes | None:
  """Read base file bytes from bundle.base_rev."""
  if not bundle.base_rev:
    return None
  return _read_git_blob(repo_root, bundle.base_rev, rel_path)


def read_symbolic_branch_name(repo_root: Path) -> str | None:
  """Return the active symbolic branch short name for repo_root, or None on detached HEAD."""
  result = run_git_process(
    repo_root,
    "symbolic-ref",
    "--quiet",
    "--short",
    "--end-of-options",
    "HEAD",
  )
  branch = result.stdout.strip()
  return branch if result.returncode == 0 and branch else None


def has_commits_ahead_of_default(repo_root: Path) -> bool:
  """Return whether HEAD has at least one local commit ahead of origin/main or main."""
  for upstream in ("origin/main", "main"):
    probe = run_git_process(
      repo_root,
      "rev-list",
      "--count",
      "--end-of-options",
      f"{upstream}..HEAD",
    )
    if probe.returncode == 0 and probe.stdout.strip().isdigit():
      return int(probe.stdout.strip()) > 0
  return False


def run_git(repo_root: Path, *git_args: str) -> str:
  """Execute a checked read-only git command rooted at repo_root."""
  return git_check_output(repo_root, *git_args)


def is_test_path(rel_path: str) -> bool:
  """Return whether rel_path is a test or test-support module across supported conventions."""
  norm = rel_path.replace("\\", "/")
  wrapped = f"/{norm}"
  parent_segments = norm.rsplit("/", 1)[0].split("/") if "/" in norm else []
  return (
    ".test." in norm
    or "/test_" in wrapped
    or "/tests/" in wrapped
    or any(seg.endswith("_test") and len(seg) > len("_test") for seg in parent_segments)
    or norm.endswith(("_tests.rs", "_test.rs", "_test.ts", "_test.py", "conftest.py"))
    or "test_support." in norm
    or "test.utils." in norm
  )


def _resolve_override_binary(raw_override: str, repo_root: Path, effective_root: Path) -> Path:
  override_path = Path(raw_override)
  if override_path.is_absolute():
    if override_path.is_file():
      return override_path
  elif ".." not in override_path.parts:
    for base_dir in (repo_root, effective_root):
      candidate = base_dir / override_path
      if candidate.is_file():
        return candidate
  msg = f"REPO_LINT_BIN points to missing executable: {override_path}"
  raise FileNotFoundError(msg)


def _parse_name_status_nul(repo_root: Path, base: str) -> tuple[list[str], list[str]]:
  tokens = run_git(repo_root, "diff", "-M", "--name-status", "-z", "--end-of-options", base).split(
    "\0"
  )
  changed_files: list[str] = []
  file_labels: list[str] = []
  index = 0

  while index < len(tokens) - 1:
    status = tokens[index]
    if not status:
      index += 1
      continue
    if status.startswith(("R", "C")) and index + 2 < len(tokens):
      old_path, new_path = tokens[index + 1], tokens[index + 2]
      verb = "renamed" if status.startswith("R") else "copied"
      changed_files.append(new_path)
      file_labels.append(f"{new_path} ({verb} from {old_path})")
      index += 3
    else:
      path = tokens[index + 1]
      changed_files.append(path)
      file_labels.append(_label_single_status(status, path))
      index += 2

  return changed_files, file_labels


def _label_single_status(status: str, path: str) -> str:
  if status.startswith("D"):
    return f"{path} (deleted)"
  if status.startswith("A"):
    return f"{path} (added)"
  return path


def _collect_untracked(
  repo_root: Path,
  changed_files: list[str],
  file_labels: list[str],
  per_file_chunks: list[tuple[str, str]],
  omitted_files: list[str],
) -> None:
  raw_untracked = run_git(repo_root, "ls-files", "--others", "--exclude-standard", "-z").split("\0")
  for rel_path in raw_untracked:
    if not rel_path or not (repo_root / rel_path).is_file():
      continue
    if rel_path not in changed_files:
      changed_files.append(rel_path)
      file_labels.append(f"{rel_path} (untracked)")
    chunk, omitted = _format_untracked_chunk(repo_root, rel_path)
    if chunk:
      per_file_chunks.append((rel_path, chunk))
    if omitted and _is_readable_text_file(repo_root, rel_path):
      omitted_files.append(rel_path)


def _format_untracked_chunk(repo_root: Path, rel_path: str) -> tuple[str, bool]:
  path = repo_root / rel_path
  if not path.is_file() or path.name in LOCKFILE_NAMES:
    return "", False

  size = path.stat().st_size
  if size > MAX_UNTRACKED_FILE_BYTES:
    note = (
      f"diff --git a/{rel_path} b/{rel_path}\n"
      f"new file ({size} bytes > {MAX_UNTRACKED_FILE_BYTES}; inspect via read_file)"
    )
    return note, True

  raw = path.read_bytes()
  if b"\x00" in raw[:BINARY_PROBE_BYTES]:
    return f"diff --git a/{rel_path} b/{rel_path}\nnew binary file ({len(raw)} bytes)", False

  lines = raw.decode("utf-8", errors="replace").splitlines()
  if not lines:
    return f"diff --git a/{rel_path} b/{rel_path}\nnew empty file", False

  numbered = "\n".join(f"+{line}" for line in lines)
  header = (
    f"diff --git a/{rel_path} b/{rel_path}\nnew file\n"
    f"--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,{len(lines)} @@\n"
  )
  return f"{header}{numbered}", False


def _is_readable_text_file(repo_root: Path, rel_path: str) -> bool:
  path = repo_root / rel_path
  if path.name in LOCKFILE_NAMES or not path.is_file():
    return False
  with path.open("rb") as handle:
    sample = handle.read(BINARY_PROBE_BYTES)
  return b"\x00" not in sample


def _split_diff_chunks(raw_diff: str) -> list[str]:
  chunks: list[str] = []
  current: list[str] = []
  for line in raw_diff.splitlines():
    if line.startswith(DIFF_GIT_HEADER_PREFIX) and current:
      chunks.append("\n".join(current))
      current = [line]
    else:
      current.append(line)
  if current:
    chunks.append("\n".join(current))
  return chunks


def _extract_chunk_path(chunk: str, known_paths: Sequence[str]) -> str:
  first_line = chunk.partition("\n")[0]
  for candidate in known_paths:
    if first_line.endswith(f" b/{candidate}"):
      return candidate
  if first_line.startswith(DIFF_SRC_HEADER_PREFIX):
    _, sep, rhs = first_line.removeprefix(DIFF_SRC_HEADER_PREFIX).partition(" b/")
    if sep:
      return rhs
  return ""


def _diff_sort_key(item: tuple[str, str]) -> tuple[int, str]:
  rel_path = item[0]
  if rel_path.endswith((".md", ".yaml", ".yml", ".toml", ".json")):
    return (2, rel_path)
  if is_test_path(rel_path):
    return (1, rel_path)
  return (0, rel_path)


def _is_safe_base_ref(value: str) -> bool:
  return bool(value) and all(
    ch.isascii() and (ch.isalnum() or ch in SAFE_BASE_REF_SYMBOLS) for ch in value
  )


def _commit_subjects(repo_root: Path, rev_range: str) -> tuple[str, ...]:
  raw_log = run_git(repo_root, "log", "--reverse", "--format=%h %s", "--end-of-options", rev_range)
  return tuple(line for line in raw_log.splitlines() if line)


def _verify_commit(repo_root: Path, rev: str, base: str) -> str:
  result = run_git_process(
    repo_root,
    "rev-parse",
    "--verify",
    "--quiet",
    "--end-of-options",
    f"{rev}^{{commit}}",
  )
  if result.returncode != 0:
    msg = f"Unknown git commit revision '{rev}' in base '{base}'"
    raise ValueError(msg)
  return result.stdout.strip()


def _read_git_blob(repo_root: Path, rev: str, rel_path: str) -> bytes | None:
  res = subprocess.run(
    [
      resolve_executable("git"),
      "-C",
      str(repo_root),
      "show",
      "--end-of-options",
      f"{rev}:{rel_path}",
    ],
    env=_clean_git_env(),
    check=False,
    capture_output=True,
    timeout=GIT_COMMAND_TIMEOUT_SECONDS,
  )
  return res.stdout if res.returncode == 0 else None


def _clean_git_env() -> dict[str, str] | None:
  if not (os.environ.keys() & GIT_REPO_ENV_VARS):
    return None
  return {
    key: val
    for key, val in os.environ.items()
    if key not in GIT_REPO_ENV_VARS and not (os.name == "nt" and val == "")
  }
