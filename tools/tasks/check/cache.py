"""Content-addressed two-level file hashing, digest computation, and atomic cache stamps."""

import contextlib
import dataclasses
import hashlib
import json
import os
import threading
import uuid
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from tools.ci import git_cli
from tools.ci.decoders import load_json_object


CACHE_SCHEMA_VERSION = 2
DEFAULT_CACHE_DIR_PATH = ".cache/check"
FILES_CACHE_FILENAME = "_files.json"
IGNORED_WALK_DIRS = frozenset(
  {
    ".cache",
    ".git",
    ".hypothesis",
    ".venv",
    "__pycache__",
    "node_modules",
    "target",
  }
)
MAX_EXPLAIN_FILES = 3
META_KEY = "__meta__"
STAT_TRIPLE_LEN = 3


@dataclasses.dataclass(frozen=True)
class CacheVerdict:
  """Cache hit/miss evaluation paired with computed digest and stamped inputs."""

  hit: bool
  reason: str
  digest: str
  stamped_inputs: dict[str, str]


@dataclasses.dataclass(frozen=True)
class StampTarget:
  """On-disk cache stamp path and required build output preconditions."""

  repo_root: Path
  stamp_path: Path
  expected_outputs: tuple[Path, ...] = ()
  output_hashes: dict[str, str] = dataclasses.field(default_factory=dict)
  require_vsix_archive: bool = False


class FileHashCache:
  """Two-level file hash cache (stat fast path -> canonical SHA-256 content digest)."""

  def __init__(self, cache_path: Path, entries: dict[str, tuple[int, int, str]]) -> None:
    self._cache_path = cache_path
    self._entries = entries
    self._lock = threading.Lock()
    self._dirty = False

  @classmethod
  def load(cls, cache_path: Path) -> FileHashCache:
    """Load persisted stat->sha256 entries, tolerating missing or corrupt cache files."""
    if not cache_path.is_file():
      return cls(cache_path, {})
    with contextlib.suppress(OSError, TypeError, ValueError):
      raw = load_json_object(cache_path.read_text(encoding="utf-8"))
      raw_files = raw.get("files")
      if raw.get("schema_version") == CACHE_SCHEMA_VERSION and isinstance(raw_files, dict):
        entries: dict[str, tuple[int, int, str]] = {}
        for relative_path, raw_item in cast("dict[object, object]", raw_files).items():
          if isinstance(relative_path, str) and isinstance(raw_item, list):
            item = cast("list[object]", raw_item)
            if (
              len(item) == STAT_TRIPLE_LEN
              and type(item[0]) is int
              and type(item[1]) is int
              and isinstance(item[2], str)
            ):
              entries[relative_path] = (item[0], item[1], item[2])
        return cls(cache_path, entries)
    return cls(cache_path, {})

  def hash_files(
    self,
    repo_root: Path,
    relative_paths: Sequence[str],
    *,
    force_rehash: bool = False,
  ) -> dict[str, str]:
    """Return canonical relative_path -> sha256 hashes, reusing stat-matching cache entries."""
    result: dict[str, str] = {}
    for relative_path in sorted(set(relative_paths)):
      sha = self._hash_one(relative_path, repo_root / relative_path, force_rehash=force_rehash)
      if sha is not None:
        result[relative_path] = sha
    return result

  def hash_paths(
    self,
    repo_root: Path,
    paths: Sequence[Path],
    *,
    force_rehash: bool = False,
  ) -> dict[str, str]:
    """Return display_key -> sha256 hashes for existing output paths inside or outside repo_root."""
    result: dict[str, str] = {}
    for path in paths:
      key = display_output_path(path, repo_root)
      sha = self._hash_one(key, path, force_rehash=force_rehash)
      if sha is not None:
        result[key] = sha
    return dict(sorted(result.items()))

  def prune_missing(self, live_keys: Sequence[str]) -> None:
    """Drop cache entries for paths no longer present in the live file or output key set."""
    live = set(live_keys)
    with self._lock:
      for key in [k for k in self._entries if k not in live]:
        del self._entries[key]
        self._dirty = True

  def save(self) -> None:
    """Persist dirty cache entries atomically to disk."""
    with self._lock:
      if not self._dirty:
        return
      payload = {
        relative_path: [sz, mt, sha]
        for relative_path, (sz, mt, sha) in sorted(self._entries.items())
      }
      self._dirty = False
    write_json_atomic(self._cache_path, {"schema_version": CACHE_SCHEMA_VERSION, "files": payload})

  def _hash_one(self, key: str, full_path: Path, *, force_rehash: bool) -> str | None:
    try:
      st = full_path.stat()
    except OSError:
      return None
    if not force_rehash:
      with self._lock:
        hit = self._entries.get(key)
        if hit is not None and hit[0] == st.st_size and hit[1] == st.st_mtime_ns:
          return hit[2]
    try:
      sha = hashlib.sha256(full_path.read_bytes()).hexdigest()
    except OSError:
      return None
    with self._lock:
      self._entries[key] = (st.st_size, st.st_mtime_ns, sha)
      self._dirty = True
    return sha


def walk_repo_tree(repo_root: Path) -> tuple[tuple[str, ...], str]:
  """Walk non-ignored repository files and compute a `.gitignore`-aligned manifest digest."""
  ignored_dirs, ignored_files = _query_git_ignored(repo_root)
  files: list[str] = []
  dirs_seen: list[str] = []
  for root_str, dirs, names in os.walk(repo_root):
    current_dir = Path(root_str)
    current_relative = (
      "" if current_dir == repo_root else current_dir.relative_to(repo_root).as_posix()
    )
    dirs[:] = sorted(
      d
      for d in dirs
      if d not in IGNORED_WALK_DIRS
      and (f"{current_relative}/{d}" if current_relative else d) not in ignored_dirs
    )
    if current_relative:
      dirs_seen.append(current_relative)
    for name in sorted(names):
      relative_path = f"{current_relative}/{name}" if current_relative else name
      if relative_path not in ignored_files:
        files.append(relative_path)
  files.sort()
  dirs_seen.sort()
  return tuple(files), hash_tokens((*files, "", *dirs_seen))


def compute_node_digest(
  node_id: str,
  *,
  commands: Sequence[str],
  env: Mapping[str, str],
  raw_inputs: Mapping[str, str],
  extra_tokens: Sequence[str] = (),
) -> tuple[str, dict[str, str]]:
  """Compute canonical null-delimited SHA-256 node digest and stamped input map."""
  env_tokens = tuple(f"{k}={v}" for k, v in sorted(env.items()))
  meta = hash_tokens(
    (str(CACHE_SCHEMA_VERSION), node_id, *env_tokens, "\x1f", *commands, "\x1f", *extra_tokens)
  )
  stamped = {**dict(sorted(raw_inputs.items())), META_KEY: meta}
  digest = hash_tokens(tuple(f"{k}\x1e{v}" for k, v in sorted(stamped.items())))
  return digest, stamped


def evaluate_stamp(
  target: StampTarget,
  digest: str,
  stamped_inputs: dict[str, str],
  *,
  force_reason: str | None = None,
) -> CacheVerdict:
  """Evaluate cache hit/miss against persisted stamp and required on-disk output digests."""
  miss = _find_miss_precondition(target, force_reason=force_reason)
  if miss is not None:
    return CacheVerdict(False, miss, digest, stamped_inputs)
  stamp = read_stamp(target.stamp_path)
  if stamp is None:
    return CacheVerdict(False, "no cache stamp", digest, stamped_inputs)
  if stamp[0] != digest:
    return CacheVerdict(False, _explain_diff(stamp[1], stamped_inputs), digest, stamped_inputs)
  for out_path in target.expected_outputs:
    key = display_output_path(out_path, target.repo_root)
    if stamp[2].get(key) != target.output_hashes.get(key):
      return CacheVerdict(False, f"stale output: {key}", digest, stamped_inputs)
  return CacheVerdict(True, "up to date", digest, stamped_inputs)


def read_stamp(path: Path) -> tuple[str, dict[str, str], dict[str, str]] | None:
  """Read and validate a persisted node stamp JSON file."""
  if not path.is_file():
    return None
  with contextlib.suppress(OSError, TypeError, ValueError):
    raw = load_json_object(path.read_text(encoding="utf-8"))
    digest, raw_in, raw_out = raw.get("digest"), raw.get("inputs"), raw.get("outputs", {})
    if (
      raw.get("schema_version") == CACHE_SCHEMA_VERSION
      and isinstance(digest, str)
      and isinstance(raw_in, dict)
      and isinstance(raw_out, dict)
    ):
      in_map = _decode_str_dict(cast("dict[object, object]", raw_in))
      out_map = _decode_str_dict(cast("dict[object, object]", raw_out))
      if in_map is not None and out_map is not None:
        return digest, in_map, out_map
  return None


def save_stamp(
  path: Path,
  node_id: str,
  digest: str,
  stamped_inputs: Mapping[str, str],
  stamped_outputs: Mapping[str, str] | None = None,
) -> None:
  """Atomically persist a successful node cache stamp."""
  write_json_atomic(
    path,
    {
      "schema_version": CACHE_SCHEMA_VERSION,
      "node_id": node_id,
      "digest": digest,
      "inputs": dict(stamped_inputs),
      "outputs": dict(stamped_outputs) if stamped_outputs else {},
    },
  )


def delete_stamp(path: Path) -> None:
  """Remove a stale node cache stamp on failure."""
  with contextlib.suppress(OSError):
    path.unlink(missing_ok=True)


def display_output_path(path: Path, repo_root: Path) -> str:
  """Format an output path relative to repo_root when nested, otherwise as full POSIX path."""
  return (
    path.relative_to(repo_root).as_posix() if path.is_relative_to(repo_root) else path.as_posix()
  )


def hash_tokens(tokens: Sequence[str]) -> str:
  """Compute canonical null-delimited SHA-256 hex digest over UTF-8 tokens."""
  hasher = hashlib.sha256()
  for token in tokens:
    hasher.update(token.encode("utf-8"))
    hasher.update(b"\0")
  return hasher.hexdigest()


def write_json_atomic(path: Path, payload: Mapping[str, object]) -> None:
  """Write compact sorted JSON to a sibling temp file and atomically replace target."""
  path.parent.mkdir(parents=True, exist_ok=True)
  temp_path = path.parent / f".{path.name}.tmp.{uuid.uuid4().hex}"
  encoded = (json.dumps(payload, separators=(",", ":"), sort_keys=True) + "\n").encode("utf-8")
  try:
    temp_path.write_bytes(encoded)
    temp_path.replace(path)
  except BaseException:
    with contextlib.suppress(OSError):
      temp_path.unlink(missing_ok=True)
    raise


def _query_git_ignored(repo_root: Path) -> tuple[frozenset[str], frozenset[str]]:
  if not (repo_root / ".git").exists():
    return frozenset(), frozenset()
  with contextlib.suppress(OSError, RuntimeError, ValueError):
    result = git_cli.run_git(
      repo_root, "ls-files", "--others", "-i", "--exclude-standard", "--directory", "-z"
    )
    if result.returncode == 0:
      ig_dirs: set[str] = set()
      ig_files: set[str] = set()
      for entry in result.stdout.split("\0"):
        if not entry:
          continue
        if entry.endswith("/"):
          ig_dirs.add(entry.rstrip("/"))
        else:
          ig_files.add(entry)
      return frozenset(ig_dirs), frozenset(ig_files)
  return frozenset(), frozenset()


def _decode_str_dict(items: Mapping[object, object]) -> dict[str, str] | None:
  if all(isinstance(k, str) and isinstance(v, str) for k, v in items.items()):
    return {str(k): str(v) for k, v in items.items()}
  return None


def _find_miss_precondition(target: StampTarget, *, force_reason: str | None) -> str | None:
  if force_reason:
    return f"forced: {force_reason}"
  for out_path in target.expected_outputs:
    if not out_path.exists():
      return f"missing output: {display_output_path(out_path, target.repo_root)}"
  if target.require_vsix_archive and not any(
    (target.repo_root / "target/vscode-tarski").glob("*.vsix")
  ):
    return "missing output: target/vscode-tarski/*.vsix"
  return None


def _explain_diff(old_in: Mapping[str, str], new_in: Mapping[str, str]) -> str:
  parts = ["config/env/structure changed"] if old_in.get(META_KEY) != new_in.get(META_KEY) else []
  old_files = {k: v for k, v in old_in.items() if k != META_KEY}
  new_files = {k: v for k, v in new_in.items() if k != META_KEY}
  for label, items in (
    ("changed", sorted(k for k in new_files if k in old_files and old_files[k] != new_files[k])),
    ("added", sorted(k for k in new_files if k not in old_files)),
    ("deleted", sorted(k for k in old_files if k not in new_files)),
  ):
    if items:
      extra = len(items) - MAX_EXPLAIN_FILES
      head = ", ".join(items[:MAX_EXPLAIN_FILES])
      parts.append(f"{label}: {head} (+{extra} more)" if extra > 0 else f"{label}: {head}")
  return "; ".join(parts) or "digest changed"
