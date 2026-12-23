"""Git diff collection, status parsing, S0 tarski binary handoff, and prompt budget packing."""

import dataclasses
import hashlib
import os
import shutil
import subprocess
import tempfile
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
MAX_OVERSIZED_DIGEST_BYTES = 16 * 1024 * 1024
UNTRACKED_STAGE_BATCH_SIZE = 128
BINARY_PROBE_BYTES = 8_192
TARSKI_BUILD_TIMEOUT_SECONDS = 120
TARSKI_DIGEST_TIMEOUT_SECONDS = 60

LOCKFILE_NAMES = frozenset({"Cargo.lock", "mise.lock", "package-lock.json", "uv.lock"})
SAFE_BASE_REF_SYMBOLS = frozenset("_.~^/@{}-")
DIFF_GIT_HEADER_PREFIX = "diff --git "
DIFF_SOURCE_HEADER_PREFIX = "diff --git a/"
PASS1_CACHE_POSIX_PATH = ".cache/review_loop_pass1.json"
MIN_HEX_SHA_LEN = 7
_HEX_CHARS = frozenset("0123456789abcdefABCDEF")


@dataclasses.dataclass(frozen=True)
class DiffFileChunk:
  """Single non-lockfile per-file diff chunk with pre-classified omission metadata."""

  path: str
  text: str
  can_omit: bool = True
  pre_omitted: bool = False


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
  file_chunks: tuple[DiffFileChunk, ...] = ()


def run_tarski_digest(request_json: str, *, repo_root: Path = DEFAULT_REPO_ROOT) -> str:
  """Execute Stratum S0 tarski digest extraction via stdin with a bounded timeout."""
  binary = resolve_tarski_binary(repo_root)
  completed = subprocess.run(
    [str(binary), "--root", str(repo_root), "digest"],
    input=request_json,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=TARSKI_DIGEST_TIMEOUT_SECONDS,
  )
  if completed.returncode != 0:
    detail = completed.stderr.strip() or completed.stdout.strip()
    suffix = f": {detail}" if detail else ""
    message = f"tarski digest failed with exit code {completed.returncode}{suffix}"
    raise RuntimeError(message)
  return completed.stdout


def resolve_tarski_binary(repo_root: Path = DEFAULT_REPO_ROOT) -> Path:
  """Resolve prebuilt TARSKI_BIN (fail-fast) or reuse/build warm local debug tarski."""
  effective_root = (
    repo_root if (repo_root / "tools" / "tarski" / "Cargo.toml").is_file() else DEFAULT_REPO_ROOT
  )
  raw_override = os.environ.get("TARSKI_BIN", "").strip()
  if raw_override:
    return _resolve_override_binary(raw_override, repo_root, effective_root)

  lint_dir = effective_root / "tools" / "tarski"
  exe_name = "tarski.exe" if os.name == "nt" else "tarski"
  raw_target_dir = os.environ.get("CARGO_TARGET_DIR", "").strip()
  target_root = Path(raw_target_dir) if raw_target_dir else lint_dir / "target"
  if not target_root.is_absolute():
    target_root = effective_root / target_root
  compiled = target_root / "debug" / exe_name

  crates_dir = lint_dir / "crates"
  if (crates_dir / "tarski").is_dir():
    source_roots = [d for d in (crates_dir / "tarski", crates_dir / "tarski_core") if d.is_dir()]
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
  newest_source = max((p.stat().st_mtime for p in sources if p.is_file()), default=0.0)
  if compiled.is_file() and compiled.stat().st_mtime >= newest_source:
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
      "tarski",
    ],
    cwd=effective_root,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=TARSKI_BUILD_TIMEOUT_SECONDS,
  )
  if build.returncode != 0:
    detail = build.stderr.strip() or build.stdout.strip()
    suffix = f": {detail}" if detail else ""
    message = f"cargo build for tarski failed with exit code {build.returncode}{suffix}"
    raise RuntimeError(message)
  if not compiled.is_file():
    message = f"cargo build completed without producing {compiled}"
    raise FileNotFoundError(message)
  return compiled


def collect_changes(base: str, repo_root: Path = DEFAULT_REPO_ROOT) -> DiffBundle:
  """Collect tracked and untracked changes against base within the inline diff budget."""
  resolved = resolve_base(repo_root, base)
  changed_files, file_labels, per_file_chunks = _collect_tracked_diff_chunks(
    repo_root,
    resolved.diff_target,
    targets_worktree=resolved.targets_worktree,
  )
  if resolved.targets_worktree:
    _collect_untracked(repo_root, changed_files, file_labels, per_file_chunks)

  sorted_chunks = sorted(per_file_chunks, key=_diff_sort_key)
  inline_diff, omitted_files = pack_diff_chunks(sorted_chunks)
  return DiffBundle(
    changed_files=changed_files,
    file_labels=file_labels,
    inline_diff=inline_diff,
    omitted_files=omitted_files,
    targets_worktree=resolved.targets_worktree,
    commit_subjects=resolved.commit_subjects,
    diff_target=resolved.diff_target,
    commit_range=resolved.commit_range,
    base_rev=resolved.base_rev,
    target_rev=resolved.target_rev,
    file_chunks=tuple(sorted_chunks),
  )


def collect_changes_from_trees(
  base_tree_sha: str,
  target_tree_sha: str,
  repo_root: Path = DEFAULT_REPO_ROOT,
  *,
  full_bundle: DiffBundle | None = None,
) -> DiffBundle:
  """Collect exact tracked + untracked diff between two worktree tree snapshots."""
  if not is_valid_git_tree(repo_root, base_tree_sha):
    message = f"Invalid or unavailable base git tree '{base_tree_sha}'"
    raise ValueError(message)
  if not is_valid_git_tree(repo_root, target_tree_sha):
    message = f"Invalid or unavailable target git tree '{target_tree_sha}'"
    raise ValueError(message)

  changed_files, file_labels, raw_chunks = _collect_tracked_diff_chunks(
    repo_root,
    base_tree_sha,
    target_tree_sha,
    targets_worktree=True,
  )
  per_file_chunks = [_normalize_oversized_worktree_chunk(repo_root, chunk) for chunk in raw_chunks]
  sorted_chunks = sorted(per_file_chunks, key=_diff_sort_key)
  inline_diff, omitted_files = pack_diff_chunks(sorted_chunks)
  return DiffBundle(
    changed_files=changed_files,
    file_labels=file_labels,
    inline_diff=inline_diff,
    omitted_files=omitted_files,
    targets_worktree=True,
    commit_subjects=full_bundle.commit_subjects if full_bundle is not None else (),
    diff_target=f"{base_tree_sha}..{target_tree_sha}",
    commit_range=full_bundle.commit_range if full_bundle is not None else "",
    base_rev=base_tree_sha,
    target_rev=target_tree_sha,
    file_chunks=tuple(sorted_chunks),
  )


def capture_worktree_tree_sha(repo_root: Path = DEFAULT_REPO_ROOT) -> str:
  """Write a bounded worktree tree SHA using a seeded temp GIT_INDEX_FILE (zero index mutation)."""
  with tempfile.TemporaryDirectory(prefix="review_loop_index_") as temp_dir:
    temp_index = Path(temp_dir) / "index"
    _seed_temp_index(repo_root, temp_index)
    _run_git_with_temp_index(repo_root, temp_index, "add", "-u")
    _stage_bounded_untracked_into_temp_index(repo_root, temp_index)
    _run_git_with_temp_index(
      repo_root,
      temp_index,
      "rm",
      "--cached",
      "--ignore-unmatch",
      "--quiet",
      "--",
      PASS1_CACHE_POSIX_PATH,
    )
    tree_sha = _run_git_with_temp_index(repo_root, temp_index, "write-tree").strip()
  if not tree_sha:
    message = "git write-tree returned an empty tree SHA"
    raise RuntimeError(message)
  return tree_sha


def is_valid_git_tree(repo_root: Path, tree_sha: str) -> bool:
  """Return whether tree_sha is a syntactically valid hex SHA resolving to a git tree object."""
  if len(tree_sha) < MIN_HEX_SHA_LEN or not all(char in _HEX_CHARS for char in tree_sha):
    return False
  probe = run_git_process(repo_root, "cat-file", "-t", "--end-of-options", tree_sha)
  return probe.returncode == 0 and probe.stdout.strip() == "tree"


def pack_diff_chunks(
  chunks: Sequence[DiffFileChunk],
  *,
  max_chars: int = MAX_INLINE_DIFF_CHARS,
) -> tuple[str, list[str]]:
  """Greedily pack sorted diff chunks within max_chars and return (inline_diff, omitted_files)."""
  inline_parts: list[str] = []
  omitted = list(dict.fromkeys(chunk.path for chunk in chunks if chunk.pre_omitted and chunk.path))
  omitted_set = set(omitted)
  used_chars = 0
  for chunk in chunks:
    addition = len(chunk.text) + 2
    if used_chars + addition <= max_chars:
      inline_parts.append(chunk.text)
      used_chars += addition
    elif chunk.path and chunk.can_omit and chunk.path not in omitted_set:
      omitted.append(chunk.path)
      omitted_set.add(chunk.path)
  return "\n\n".join(inline_parts), omitted


def resolve_base(repo_root: Path, base: str) -> ResolvedBase:
  """Validate base and resolve its effective git diff target and commit chain."""
  if not base or base.startswith("-") or not _is_safe_base_ref(base):
    message = f"Invalid git base revision '{base}'"
    raise ValueError(message)

  if base.endswith("..."):
    upstream = base.removesuffix("...")
    if not upstream or ".." in upstream:
      message = f"Invalid git base revision '{base}'"
      raise ValueError(message)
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
    separator = "..." if "..." in base else ".."
    left, _, right = base.partition(separator)
    if not left or not right or ".." in left or ".." in right:
      message = f"Invalid git base revision '{base}'"
      raise ValueError(message)
    left_sha = _verify_commit(repo_root, left, base)
    right_sha = _verify_commit(repo_root, right, base)
    eff_base = (
      run_git(repo_root, "merge-base", "--end-of-options", left_sha, right_sha).strip()
      if separator == "..."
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


def read_target_blob(bundle: DiffBundle, repo_root: Path, relative_path: str) -> bytes | None:
  """Read target file bytes from the live worktree or committed target_rev on range reviews."""
  if bundle.targets_worktree:
    full = repo_root / relative_path
    return full.read_bytes() if full.is_file() else None
  if not bundle.target_rev:
    return None
  return _read_git_blob(repo_root, bundle.target_rev, relative_path)


def read_base_blob(bundle: DiffBundle, repo_root: Path, relative_path: str) -> bytes | None:
  """Read base file bytes from bundle.base_rev."""
  if not bundle.base_rev:
    return None
  return _read_git_blob(repo_root, bundle.base_rev, relative_path)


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


def is_test_path(relative_path: str) -> bool:
  """Return whether relative_path is a test or testing-directory module across conventions."""
  norm = relative_path.replace("\\", "/")
  wrapped = f"/{norm}"
  parent_segments = norm.rsplit("/", 1)[0].split("/") if "/" in norm else []
  return (
    "/tests/" in wrapped
    or "/testing/" in wrapped
    or wrapped.endswith(("/testing.rs", "/conftest.py"))
    or any(segment.endswith("_test") and len(segment) > len("_test") for segment in parent_segments)
    or norm.endswith(("_test.rs", "_test.ts", "_test.py"))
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
  message = f"TARSKI_BIN points to missing executable: {override_path}"
  raise FileNotFoundError(message)


def _collect_tracked_diff_chunks(
  repo_root: Path,
  *diff_targets: str,
  targets_worktree: bool,
) -> tuple[list[str], list[str], list[DiffFileChunk]]:
  changed_files, file_labels, deleted_files = _parse_name_status_nul(repo_root, *diff_targets)
  raw_diff = run_git(
    repo_root,
    "diff",
    "-M",
    "--no-ext-diff",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--unified=3",
    "--end-of-options",
    *diff_targets,
  )
  chunks = _build_tracked_chunks(
    repo_root,
    raw_diff,
    changed_files,
    deleted_files,
    targets_worktree=targets_worktree,
  )
  return changed_files, file_labels, chunks


def _parse_name_status_nul(
  repo_root: Path, *diff_targets: str
) -> tuple[list[str], list[str], set[str]]:
  tokens = run_git(
    repo_root, "diff", "-M", "--name-status", "-z", "--end-of-options", *diff_targets
  ).split("\0")
  changed_files: list[str] = []
  file_labels: list[str] = []
  deleted_files: set[str] = set()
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
      if status.startswith("D"):
        deleted_files.add(path)
      index += 2

  return changed_files, file_labels, deleted_files


def _label_single_status(status: str, path: str) -> str:
  if status.startswith("D"):
    return f"{path} (deleted)"
  if status.startswith("A"):
    return f"{path} (added)"
  return path


def _build_tracked_chunks(
  repo_root: Path,
  raw_diff: str,
  changed_files: Sequence[str],
  deleted_files: set[str],
  *,
  targets_worktree: bool,
) -> list[DiffFileChunk]:
  known_paths = sorted(changed_files, key=len, reverse=True)
  per_file_chunks: list[DiffFileChunk] = []
  for raw_chunk in _split_diff_chunks(raw_diff):
    chunk = raw_chunk.strip()
    if not chunk:
      continue
    relative_path = _extract_chunk_path(chunk, known_paths)
    if Path(relative_path).name not in LOCKFILE_NAMES:
      can_omit = _can_omit_tracked_chunk(
        repo_root, relative_path, chunk, deleted_files, targets_worktree=targets_worktree
      )
      per_file_chunks.append(DiffFileChunk(path=relative_path, text=chunk, can_omit=can_omit))
  return per_file_chunks


def _can_omit_tracked_chunk(
  repo_root: Path,
  relative_path: str,
  chunk: str,
  deleted_files: set[str],
  *,
  targets_worktree: bool,
) -> bool:
  if not relative_path or relative_path in deleted_files or _is_binary_chunk(chunk):
    return False
  if targets_worktree:
    return _is_readable_text_file(repo_root, relative_path)
  return True


def _is_binary_chunk(chunk: str) -> bool:
  return "\nBinary files " in chunk or "\nGIT binary patch" in chunk


def _normalize_oversized_worktree_chunk(repo_root: Path, chunk: DiffFileChunk) -> DiffFileChunk:
  if not chunk.path:
    return chunk
  disk_path = repo_root / chunk.path
  if not disk_path.is_file() or not _is_untracked_worktree_path(repo_root, chunk.path):
    return chunk
  size = disk_path.stat().st_size
  if size <= MAX_UNTRACKED_FILE_BYTES:
    return chunk
  return _oversized_diff_chunk(repo_root, chunk.path, size)


def _is_untracked_worktree_path(repo_root: Path, relative_path: str) -> bool:
  probe = run_git_process(repo_root, "ls-files", "--error-unmatch", "--", relative_path)
  return probe.returncode != 0


def _collect_untracked(
  repo_root: Path,
  changed_files: list[str],
  file_labels: list[str],
  per_file_chunks: list[DiffFileChunk],
) -> None:
  for relative_path in _list_untracked_paths(repo_root):
    if relative_path not in changed_files:
      changed_files.append(relative_path)
      file_labels.append(f"{relative_path} (untracked)")
    chunk = _format_untracked_chunk(repo_root, relative_path)
    if chunk is not None:
      per_file_chunks.append(chunk)


def _seed_temp_index(repo_root: Path, temp_index: Path) -> None:
  raw_index = run_git(repo_root, "rev-parse", "--git-path", "index").strip()
  live_index = Path(raw_index) if Path(raw_index).is_absolute() else (repo_root / raw_index)
  if live_index.is_file():
    shutil.copy2(live_index, temp_index)
    return
  probe = run_git_process(repo_root, "rev-parse", "--verify", "--quiet", "HEAD^{tree}")
  if probe.returncode == 0:
    _run_git_with_temp_index(repo_root, temp_index, "read-tree", "HEAD")


def _stage_bounded_untracked_into_temp_index(repo_root: Path, temp_index: Path) -> None:
  bounded: list[str] = []
  oversized_lines: list[str] = []
  for relative_path in _list_untracked_paths(repo_root):
    full_path = repo_root / relative_path
    st = full_path.stat()
    if st.st_size <= MAX_UNTRACKED_FILE_BYTES:
      bounded.append(relative_path)
    else:
      stub = _oversized_untracked_stub(full_path, relative_path, st.st_size, st.st_mtime_ns)
      blob_sha = _run_git_with_temp_index(
        repo_root, temp_index, "hash-object", "-w", "--stdin", stdin_text=stub
      ).strip()
      oversized_lines.append(f"100644 blob {blob_sha}\t{relative_path}\0")

  for start in range(0, len(bounded), UNTRACKED_STAGE_BATCH_SIZE):
    batch = bounded[start : start + UNTRACKED_STAGE_BATCH_SIZE]
    _run_git_with_temp_index(repo_root, temp_index, "add", "--", *batch)

  if oversized_lines:
    _run_git_with_temp_index(
      repo_root,
      temp_index,
      "update-index",
      "-z",
      "--index-info",
      stdin_text="".join(oversized_lines),
    )


def _oversized_untracked_stub(full_path: Path, relative_path: str, size: int, mtime_ns: int) -> str:
  hasher = hashlib.blake2s(digest_size=8)
  remaining = MAX_OVERSIZED_DIGEST_BYTES
  with full_path.open("rb") as handle:
    while remaining > 0:
      block = handle.read(min(65_536, remaining))
      if not block:
        break
      hasher.update(block)
      remaining -= len(block)
  if size > MAX_OVERSIZED_DIGEST_BYTES:
    hasher.update(f":{mtime_ns}".encode("ascii"))
  return f"oversized untracked {relative_path} ({size} bytes, {hasher.hexdigest()})\n"


def _list_untracked_paths(repo_root: Path) -> list[str]:
  raw_untracked = run_git(repo_root, "ls-files", "--others", "--exclude-standard", "-z").split("\0")
  return [
    relative_path
    for relative_path in raw_untracked
    if relative_path
    and relative_path != PASS1_CACHE_POSIX_PATH
    and Path(relative_path).name not in LOCKFILE_NAMES
    and (repo_root / relative_path).is_file()
  ]


def _format_untracked_chunk(repo_root: Path, relative_path: str) -> DiffFileChunk | None:
  path = repo_root / relative_path
  if not path.is_file() or path.name in LOCKFILE_NAMES:
    return None

  size = path.stat().st_size
  if size > MAX_UNTRACKED_FILE_BYTES:
    return _oversized_diff_chunk(repo_root, relative_path, size)

  raw = path.read_bytes()
  if b"\x00" in raw[:BINARY_PROBE_BYTES]:
    return DiffFileChunk(
      path=relative_path,
      text=f"diff --git a/{relative_path} b/{relative_path}\nnew binary file ({len(raw)} bytes)",
      can_omit=False,
    )

  lines = raw.decode("utf-8", errors="replace").splitlines()
  if not lines:
    return DiffFileChunk(
      path=relative_path,
      text=f"diff --git a/{relative_path} b/{relative_path}\nnew empty file",
    )

  numbered = "\n".join(f"+{line}" for line in lines)
  header = (
    f"diff --git a/{relative_path} b/{relative_path}\nnew file\n"
    f"--- /dev/null\n+++ b/{relative_path}\n@@ -0,0 +1,{len(lines)} @@\n"
  )
  return DiffFileChunk(path=relative_path, text=f"{header}{numbered}")


def _oversized_diff_chunk(repo_root: Path, relative_path: str, size: int) -> DiffFileChunk:
  note = (
    f"diff --git a/{relative_path} b/{relative_path}\n"
    f"new file ({size} bytes > {MAX_UNTRACKED_FILE_BYTES}; inspect via read_file)"
  )
  readable = _is_readable_text_file(repo_root, relative_path)
  return DiffFileChunk(path=relative_path, text=note, can_omit=readable, pre_omitted=readable)


def _is_readable_text_file(repo_root: Path, relative_path: str) -> bool:
  path = repo_root / relative_path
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
  if first_line.startswith(DIFF_SOURCE_HEADER_PREFIX):
    _, separator, rhs = first_line.removeprefix(DIFF_SOURCE_HEADER_PREFIX).partition(" b/")
    if separator:
      return rhs
  return ""


def _diff_sort_key(item: DiffFileChunk) -> tuple[int, int, str]:
  relative_path = item.path
  if relative_path.endswith((".md", ".yaml", ".yml", ".toml", ".json")):
    tier = 2
  elif is_test_path(relative_path):
    tier = 1
  else:
    tier = 0
  return (tier, len(item.text), relative_path)


def _is_safe_base_ref(value: str) -> bool:
  return bool(value) and all(
    char.isascii() and (char.isalnum() or char in SAFE_BASE_REF_SYMBOLS) for char in value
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
    message = f"Unknown git commit revision '{rev}' in base '{base}'"
    raise ValueError(message)
  return result.stdout.strip()


def _read_git_blob(repo_root: Path, rev: str, relative_path: str) -> bytes | None:
  result = subprocess.run(
    [
      resolve_executable("git"),
      "-C",
      str(repo_root),
      "show",
      "--end-of-options",
      f"{rev}:{relative_path}",
    ],
    env=_clean_git_env(),
    check=False,
    capture_output=True,
    timeout=GIT_COMMAND_TIMEOUT_SECONDS,
  )
  return result.stdout if result.returncode == 0 else None


def _run_git_with_temp_index(
  repo_root: Path,
  temp_index: Path,
  *git_args: str,
  stdin_text: str | None = None,
) -> str:
  base_env = _clean_git_env()
  env = dict(os.environ if base_env is None else base_env)
  if os.name == "nt":
    env = {key: value for key, value in env.items() if value != ""}
  env["GIT_INDEX_FILE"] = str(temp_index)
  completed = subprocess.run(
    [resolve_executable("git"), "-C", str(repo_root), "-c", "core.quotePath=false", *git_args],
    input=stdin_text,
    env=env,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=GIT_COMMAND_TIMEOUT_SECONDS,
  )
  if completed.returncode != 0:
    detail = completed.stderr.strip() or completed.stdout.strip()
    suffix = f": {detail}" if detail else ""
    message = f"git {' '.join(git_args)} failed with exit code {completed.returncode}{suffix}"
    raise RuntimeError(message)
  return completed.stdout


def _clean_git_env() -> dict[str, str] | None:
  if not (os.environ.keys() & GIT_REPO_ENV_VARS):
    return None
  return {
    key: value
    for key, value in os.environ.items()
    if key not in GIT_REPO_ENV_VARS and not (os.name == "nt" and value == "")
  }
