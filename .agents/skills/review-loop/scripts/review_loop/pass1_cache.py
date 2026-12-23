"""Pass-1 .cache/ persistence, Pass-1 -> Pass-2 tree resolution, and Round-2 short-circuiting."""

import contextlib
import dataclasses
import json
import tempfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop.decoders import load_json_value
from review_loop.digest import StructuralDigest
from review_loop.git_diff import (
  DEFAULT_REPO_ROOT,
  PASS1_CACHE_POSIX_PATH,
  DiffBundle,
  capture_worktree_tree_sha,
  collect_changes_from_trees,
  is_valid_git_tree,
  read_symbolic_branch_name,
)
from review_loop.rubric import UNIVERSAL_LENS_IDS, select_active_lens_ids


PASS1_CACHE_PATH = Path(PASS1_CACHE_POSIX_PATH)
MAX_PASS1_CACHE_ENTRIES = 4


@dataclasses.dataclass(frozen=True)
class Pass1CacheEntry:
  """Persisted Pass-1 worktree tree SHA and structural snapshot keyed by (branch, base_rev)."""

  branch: str
  base_rev: str
  pass1_tree_sha: str
  digest_snapshot: Mapping[str, object]


@dataclasses.dataclass(frozen=True)
class Pass2Resolution:
  """Resolved review diff bundle, restored Pass-1 snapshot, and exact-delta flag."""

  review_bundle: DiffBundle
  prior_snapshot: Mapping[str, object] | None
  exact_delta: bool


def resolve_pass2_inputs(
  full_bundle: DiffBundle,
  *,
  prior_fixes: str,
  prior_digest: Mapping[str, object] | None,
  repo_root: Path,
) -> Pass2Resolution:
  """Restore Pass-1 cache on Round 2 and diff pass1_tree_sha -> worktree when valid."""
  if not prior_fixes:
    return Pass2Resolution(review_bundle=full_bundle, prior_snapshot=None, exact_delta=False)

  cached: Pass1CacheEntry | None = None
  if full_bundle.targets_worktree and full_bundle.base_rev:
    branch = read_symbolic_branch_name(repo_root) or ""
    cached = _read_pass1_cache(repo_root, branch=branch, base_rev=full_bundle.base_rev)

  prior_snapshot = (
    prior_digest
    if prior_digest is not None
    else (cached.digest_snapshot if cached is not None else None)
  )
  if cached is not None and is_valid_git_tree(repo_root, cached.pass1_tree_sha):
    pass2_tree_sha = capture_worktree_tree_sha(repo_root)
    delta_bundle = collect_changes_from_trees(
      cached.pass1_tree_sha,
      pass2_tree_sha,
      repo_root=repo_root,
      full_bundle=full_bundle,
    )
    return Pass2Resolution(
      review_bundle=delta_bundle, prior_snapshot=prior_snapshot, exact_delta=True
    )
  return Pass2Resolution(
    review_bundle=full_bundle, prior_snapshot=prior_snapshot, exact_delta=False
  )


def maybe_short_circuit_round2(
  delta_bundle: DiffBundle,
  digest: StructuralDigest,
  *,
  force_round2: bool,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> dict[str, object] | None:
  """Short-circuit Round 2 at Stage 0 on empty deltas or passive non-specialist-owned docs."""
  if not delta_bundle.inline_diff and not delta_bundle.omitted_files:
    return _clean_round2_report(delta_bundle, digest, skipped_reason="empty_pass2_delta")
  if (
    not force_round2
    and delta_bundle.changed_files
    and all(_is_doc_or_dictionary_path(path) for path in delta_bundle.changed_files)
    and len(select_active_lens_ids(delta_bundle.changed_files, repo_root=repo_root))
    == len(UNIVERSAL_LENS_IDS)
  ):
    return _clean_round2_report(delta_bundle, digest, skipped_reason="non_logic_pass2_delta")
  return None


def persist_pass1_cache(
  repo_root: Path,
  full_bundle: DiffBundle,
  digest: StructuralDigest,
) -> dict[str, str]:
  """Snapshot Pass-1 worktree tree SHA and digest baseline atomically under .cache/."""
  branch = read_symbolic_branch_name(repo_root) or ""
  pass1_tree_sha = capture_worktree_tree_sha(repo_root)
  _upsert_pass1_cache(
    repo_root,
    Pass1CacheEntry(
      branch=branch,
      base_rev=full_bundle.base_rev,
      pass1_tree_sha=pass1_tree_sha,
      digest_snapshot=digest.snapshot.to_dict(),
    ),
  )
  return {
    "branch": branch,
    "base_rev": full_bundle.base_rev,
    "pass1_tree_sha": pass1_tree_sha,
  }


def refresh_pass1_cache_after_arbiter(
  repo_root: Path,
  arbiter_state: Mapping[str, object],
  final_payload: Mapping[str, object],
) -> None:
  """Update persisted Pass-1 cache snapshot with Stage-2 Arbiter architectural_notes."""
  if str(arbiter_state.get("prior_fixes", "")).strip():
    return
  raw_meta = arbiter_state.get("pass1_cache_meta")
  if not isinstance(raw_meta, Mapping):
    return
  meta = cast("Mapping[str, object]", raw_meta)
  tree_sha = str(meta.get("pass1_tree_sha", "")).strip()
  base_rev = str(meta.get("base_rev", "")).strip()
  if not tree_sha or not base_rev:
    return
  report = cast("Mapping[str, object]", final_payload.get("report", {}))
  raw_snapshot = report.get("digest_snapshot")
  snapshot_dict = (
    dict(cast("Mapping[str, object]", raw_snapshot)) if isinstance(raw_snapshot, Mapping) else {}
  )
  raw_map = report.get("review_map")
  raw_notes = (
    cast("Mapping[str, object]", raw_map).get("architectural_notes")
    if isinstance(raw_map, Mapping)
    else ()
  )
  notes = extract_clean_strings(raw_notes)
  if notes:
    snapshot_dict["architectural_notes"] = list(notes)
  _upsert_pass1_cache(
    repo_root,
    Pass1CacheEntry(
      branch=str(meta.get("branch", "")),
      base_rev=base_rev,
      pass1_tree_sha=tree_sha,
      digest_snapshot=snapshot_dict,
    ),
  )


def extract_clean_strings(raw_value: object) -> tuple[str, ...]:
  """Extract non-empty stripped strings from a JSON sequence value."""
  if not isinstance(raw_value, Sequence) or isinstance(raw_value, (str, bytes)):
    return ()
  return tuple(
    str(item).strip() for item in cast("Sequence[object]", raw_value) if str(item).strip()
  )


def _is_doc_or_dictionary_path(relative_path: str) -> bool:
  norm = relative_path.replace("\\", "/").removeprefix("./").lstrip("/")
  if Path(norm).name.lower() == "agents.md":
    return False
  return norm.endswith(".md") or norm.startswith(("docs/", "tools/dictionaries/"))


def _clean_round2_report(
  delta_bundle: DiffBundle,
  digest: StructuralDigest,
  *,
  skipped_reason: str,
) -> dict[str, object]:
  return {
    "status": "clean",
    "skipped_reason": skipped_reason,
    "active_lenses": [],
    "macro_active": False,
    "arbiter_ran": False,
    "vetoed_count": 0,
    "touched_files": delta_bundle.changed_files,
    "omitted_files": [],
    "auto_fix": [],
    "needs_decision": [],
    "review_map": dict(digest.review_map),
    "digest_snapshot": digest.snapshot.to_dict(),
  }


def _read_pass1_cache(
  repo_root: Path,
  *,
  branch: str,
  base_rev: str,
) -> Pass1CacheEntry | None:
  if not base_rev:
    return None
  for entry in reversed(_load_pass1_entries(repo_root)):
    if entry.branch == branch and entry.base_rev == base_rev:
      return entry
  return None


def _upsert_pass1_cache(repo_root: Path, entry: Pass1CacheEntry) -> None:
  retained = [
    existing
    for existing in _load_pass1_entries(repo_root)
    if not (existing.branch == entry.branch and existing.base_rev == entry.base_rev)
  ]
  retained.append(entry)
  capped = retained[-MAX_PASS1_CACHE_ENTRIES:]

  cache_path = repo_root / PASS1_CACHE_PATH
  cache_path.parent.mkdir(parents=True, exist_ok=True)
  payload = {
    "entries": [
      {
        "branch": item.branch,
        "base_rev": item.base_rev,
        "pass1_tree_sha": item.pass1_tree_sha,
        "digest_snapshot": dict(item.digest_snapshot),
      }
      for item in capped
    ]
  }
  serialized = f"{json.dumps(payload, indent=2)}\n"
  tmp_path: Path | None = None
  try:
    with tempfile.NamedTemporaryFile(
      mode="w",
      encoding="utf-8",
      dir=cache_path.parent,
      prefix="review_loop_pass1_",
      suffix=".tmp",
      delete=False,
    ) as handle:
      tmp_path = Path(handle.name)
      handle.write(serialized)
      handle.flush()
    tmp_path.replace(cache_path)
  except Exception:
    if tmp_path is not None:
      with contextlib.suppress(OSError):
        tmp_path.unlink()
    raise


def _load_pass1_entries(repo_root: Path) -> list[Pass1CacheEntry]:
  cache_path = repo_root / PASS1_CACHE_PATH
  if not cache_path.is_file():
    return []
  try:
    decoded = load_json_value(cache_path.read_text(encoding="utf-8"))
  except OSError, json.JSONDecodeError, ValueError:
    return []
  if not isinstance(decoded, Mapping):
    return []
  document = cast("Mapping[str, object]", decoded)
  raw_entries = document.get("entries")
  if not isinstance(raw_entries, Sequence) or isinstance(raw_entries, (str, bytes)):
    return []
  parsed: list[Pass1CacheEntry] = []
  for item in cast("Sequence[object]", raw_entries):
    if isinstance(item, Mapping):
      entry = _parse_cache_entry(cast("Mapping[str, object]", item))
      if entry is not None:
        parsed.append(entry)
  return parsed


def _parse_cache_entry(document: Mapping[str, object]) -> Pass1CacheEntry | None:
  cached_branch = str(document.get("branch", ""))
  cached_base = str(document.get("base_rev", "")).strip()
  tree_sha = str(document.get("pass1_tree_sha", "")).strip()
  if not cached_base or not tree_sha:
    return None
  raw_snapshot = document.get("digest_snapshot")
  snapshot_dict = (
    dict(cast("Mapping[str, object]", raw_snapshot)) if isinstance(raw_snapshot, Mapping) else {}
  )
  return Pass1CacheEntry(
    branch=cached_branch,
    base_rev=cached_base,
    pass1_tree_sha=tree_sha,
    digest_snapshot=snapshot_dict,
  )
