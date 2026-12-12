"""Spatial/symbol overlap and shared defect-token deduplication across reviewer lenses."""

import dataclasses
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop.git_diff import DEFAULT_REPO_ROOT
from review_loop.rubric import LensSpec


FINDING_SCHEMA: dict[str, object] = {
  "type": "object",
  "properties": {
    "findings": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "disposition": {"type": "string", "enum": ["auto_fix", "needs_decision"]},
          "severity": {"type": "string", "enum": ["high", "medium", "low"]},
          "file": {"type": "string"},
          "line_start": {"type": "integer", "minimum": 1},
          "line_end": {"type": "integer", "minimum": 1},
          "symbol": {"type": "string"},
          "title": {"type": "string"},
          "reachability": {"type": "string"},
          "why": {"type": "string"},
          "recommendation": {"type": "string"},
          "alternatives": {"type": "array", "items": {"type": "string"}},
        },
        "required": [
          "disposition",
          "severity",
          "file",
          "line_start",
          "line_end",
          "symbol",
          "title",
          "reachability",
          "why",
          "recommendation",
        ],
      },
    },
  },
  "required": ["findings"],
}

SEVERITY_RANK = {"high": 0, "medium": 1, "low": 2}
MAX_CLOSE_SPAN_GAP = 3
MAX_NARROW_SPAN_LINES = 40
MAX_HULL_MERGE_GAP = 5
MIN_TOKEN_LENGTH = 2
MAX_TRAILING_LOC_SEGMENTS = 2

STOP_WORDS = frozenset(
  {
    "a",
    "an",
    "and",
    "are",
    "as",
    "at",
    "be",
    "by",
    "can",
    "code",
    "file",
    "for",
    "from",
    "function",
    "in",
    "into",
    "is",
    "it",
    "line",
    "method",
    "module",
    "not",
    "of",
    "on",
    "or",
    "should",
    "that",
    "the",
    "this",
    "to",
    "use",
    "when",
    "with",
  }
)


@dataclasses.dataclass(frozen=True)
class _IndexedFinding:
  lens_index: int
  reviewer: str
  file_key: str
  line_start: int
  line_end: int
  norm_symbol: str
  norm_title: str
  defect_tokens: frozenset[str]
  raw: Mapping[str, object]


def normalize_repo_path(raw_file: str, repo_root: Path = DEFAULT_REPO_ROOT) -> str:
  """Normalize a file path (with optional :line[:col] suffix) to a repo-relative POSIX path."""
  root_prefix = f"{repo_root.resolve().as_posix().rstrip('/')}/"
  return _normalize_file_key(raw_file, root_prefix)


def _strip_line_col_suffix(value: str) -> str:
  result = value
  for _ in range(MAX_TRAILING_LOC_SEGMENTS):
    head, sep, tail = result.rpartition(":")
    if sep and head and tail.isascii() and tail.isdigit():
      result = head
    else:
      break
  return result


def _normalize_file_key(raw_file: str, root_prefix: str) -> str:
  cleaned = _strip_line_col_suffix(raw_file.strip().replace("\\", "/"))
  if cleaned.lower().startswith(root_prefix.lower()):
    cleaned = cleaned[len(root_prefix) :]
  return cleaned.removeprefix("./").lstrip("/")


def _emit_token(buf: list[str], tokens: set[str]) -> None:
  if len(buf) >= MIN_TOKEN_LENGTH:
    word = "".join(buf)
    if word not in STOP_WORDS:
      tokens.add(word)
  buf.clear()


def _tokenize(text: str) -> frozenset[str]:
  tokens: set[str] = set()
  buf: list[str] = []
  prev = ""
  for ch in text:
    if not (ch.isascii() and ch.isalnum()):
      _emit_token(buf, tokens)
      prev = ""
      continue
    if prev and (prev.islower() or prev.isdigit()) and ch.isupper():
      _emit_token(buf, tokens)
    buf.append(ch.lower())
    prev = ch
  _emit_token(buf, tokens)
  return frozenset(tokens)


def _index_finding(
  lens_index: int,
  reviewer: str,
  finding: Mapping[str, object],
  root_prefix: str,
) -> _IndexedFinding:
  file_key = _normalize_file_key(str(finding.get("file", "")), root_prefix)
  raw_start = int(cast("int", finding.get("line_start", 1)))
  raw_end = int(cast("int", finding.get("line_end", raw_start)))
  line_start = max(1, min(raw_start, raw_end))
  line_end = max(line_start, raw_start, raw_end)

  symbol = str(finding.get("symbol", "")).strip()
  norm_symbol = symbol.rsplit("::", 1)[-1].rsplit(".", 1)[-1].rstrip("_").lower()
  excluded = _tokenize(f"{file_key} {symbol}")

  title = str(finding.get("title", "")).strip()
  why = str(finding.get("why", ""))
  recommendation = str(finding.get("recommendation", ""))
  defect_tokens = _tokenize(f"{title} {why} {recommendation}") - excluded

  return _IndexedFinding(
    lens_index=lens_index,
    reviewer=reviewer,
    file_key=file_key,
    line_start=line_start,
    line_end=line_end,
    norm_symbol=norm_symbol,
    norm_title=title.lower(),
    defect_tokens=defect_tokens,
    raw=finding,
  )


def _are_duplicates(left: _IndexedFinding, right: _IndexedFinding) -> bool:
  if left.file_key != right.file_key:
    return False
  if left.norm_title == right.norm_title:
    return True

  gap = max(0, max(left.line_start, right.line_start) - min(left.line_end, right.line_end))
  max_len = max(left.line_end - left.line_start + 1, right.line_end - right.line_start + 1)
  spans_close = gap <= MAX_CLOSE_SPAN_GAP and max_len <= MAX_NARROW_SPAN_LINES
  same_symbol = bool(left.norm_symbol) and left.norm_symbol == right.norm_symbol

  return (spans_close or same_symbol) and bool(left.defect_tokens & right.defect_tokens)


def _representative_priority(item: _IndexedFinding) -> tuple[int, int, int, int]:
  is_decision = 1 if item.raw.get("disposition") == "needs_decision" else 0
  sev_score = -SEVERITY_RANK.get(str(item.raw.get("severity", "low")), 3)
  detail_len = len(str(item.raw.get("reachability", ""))) + len(str(item.raw.get("why", "")))
  return (is_decision, sev_score, detail_len, -item.lens_index)


def _fuse_cluster(cluster: list[_IndexedFinding]) -> dict[str, object]:
  best = max(cluster, key=_representative_priority)
  reviewers = list(
    dict.fromkeys(m.reviewer for m in sorted(cluster, key=lambda item: item.lens_index))
  )

  best_severity = min(
    (str(m.raw.get("severity", "low")) for m in cluster), key=lambda s: SEVERITY_RANK.get(s, 3)
  )
  disposition = (
    "needs_decision"
    if any(m.raw.get("disposition") == "needs_decision" for m in cluster)
    else "auto_fix"
  )

  alternatives: list[str] = []
  for member in cluster:
    raw_alts = member.raw.get("alternatives")
    if isinstance(raw_alts, list):
      for alt in cast("list[object]", raw_alts):
        alt_str = str(alt).strip()
        if alt_str and alt_str not in alternatives:
          alternatives.append(alt_str)

  min_start = min(m.line_start for m in cluster)
  max_end = max(m.line_end for m in cluster)
  span_gap = max(0, max(m.line_start for m in cluster) - min(m.line_end for m in cluster))
  line_start, line_end = (
    (min_start, max_end) if span_gap <= MAX_HULL_MERGE_GAP else (best.line_start, best.line_end)
  )

  fused: dict[str, object] = {
    **best.raw,
    "file": best.file_key,
    "line_start": line_start,
    "line_end": line_end,
    "disposition": disposition,
    "severity": best_severity,
    "reviewers": reviewers,
  }
  if alternatives:
    fused["alternatives"] = alternatives
  return fused


def _finding_sort_key(entry: Mapping[str, object]) -> tuple[int, str, int, str]:
  return (
    SEVERITY_RANK.get(str(entry.get("severity", "low")), 3),
    str(entry.get("file", "")),
    int(cast("int", entry.get("line_start", 1))),
    str(entry.get("title", "")),
  )


def aggregate_findings(
  lenses: Sequence[LensSpec],
  results: Sequence[Mapping[str, object]],
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
  """Cluster and fuse duplicate findings across isolated reviewer lenses."""
  root_prefix = f"{repo_root.resolve().as_posix().rstrip('/')}/"
  clusters: list[list[_IndexedFinding]] = []

  for lens_idx, (lens_spec, res) in enumerate(zip(lenses, results, strict=True)):
    raw_findings = res.get("findings")
    if not isinstance(raw_findings, list):
      continue
    for raw_item in cast("list[object]", raw_findings):
      if not isinstance(raw_item, Mapping):
        continue
      indexed = _index_finding(
        lens_idx,
        lens_spec.role_title,
        cast("Mapping[str, object]", raw_item),
        root_prefix,
      )
      matched_cluster = next(
        (c for c in clusters if any(_are_duplicates(member, indexed) for member in c)), None
      )
      if matched_cluster is None:
        clusters.append([indexed])
      else:
        matched_cluster.append(indexed)

  auto_fix: list[dict[str, object]] = []
  needs_decision: list[dict[str, object]] = []
  for cluster in clusters:
    fused = _fuse_cluster(cluster)
    if fused.get("disposition") == "needs_decision":
      needs_decision.append(fused)
    else:
      auto_fix.append(fused)

  auto_fix.sort(key=_finding_sort_key)
  needs_decision.sort(key=_finding_sort_key)
  return auto_fix, needs_decision
