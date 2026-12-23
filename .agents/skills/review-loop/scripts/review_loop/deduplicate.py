"""Spatial/symbol overlap and shared defect-token deduplication across reviewer lenses."""

import dataclasses
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop import schema
from review_loop.git_diff import DEFAULT_REPO_ROOT
from review_loop.rubric import LensSpec


FINDING_SCHEMA: dict[str, object] = schema.object_schema(
  {
    "findings": schema.array_field(
      schema.object_schema(
        {
          "disposition": schema.enum_field(("auto_fix", "needs_decision")),
          "severity": schema.SEVERITY_FIELD,
          "file": schema.STR_FIELD,
          "line_start": schema.POSITIVE_INT_FIELD,
          "line_end": schema.POSITIVE_INT_FIELD,
          "symbol": schema.STR_FIELD,
          "title": schema.STR_FIELD,
          "reachability": schema.STR_FIELD,
          "why": schema.STR_FIELD,
          "recommendation": schema.STR_FIELD,
          "alternatives": schema.STR_LIST_FIELD,
        },
        (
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
        ),
      )
    ),
  },
  ("findings",),
)

SEVERITY_RANK = {"high": 0, "medium": 1, "low": 2}
MAX_CLOSE_SPAN_GAP = 3
MAX_NARROW_SPAN_LINES = 40
MAX_HULL_MERGE_GAP = 5
MIN_TOKEN_LENGTH = 2
MAX_TRAILING_LOC_SEGMENTS = 2
MIN_CONTAINMENT_SHARED_TOKENS = 4
MIN_CROSS_SYMBOL_TITLE_TOKENS = 6
MIN_SYMBOL_MENTION_DEFECT_TOKENS = 2
CONTAINMENT_NUMERATOR = 3
CONTAINMENT_DENOMINATOR = 5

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


def aggregate_findings(
  lenses: Sequence[LensSpec],
  results: Sequence[Mapping[str, object]],
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
  """Cluster and fuse duplicate findings across isolated reviewer lenses."""
  root_prefix = f"{repo_root.resolve().as_posix().rstrip('/')}/"
  clusters: list[list[_IndexedFinding]] = []

  for lens_index, (lens_spec, result) in enumerate(zip(lenses, results, strict=True)):
    raw_findings = result.get("findings")
    if not isinstance(raw_findings, list):
      continue
    for raw_item in cast("list[object]", raw_findings):
      if not isinstance(raw_item, Mapping):
        continue
      indexed = _index_finding(
        lens_index,
        lens_spec.role_title,
        cast("Mapping[str, object]", raw_item),
        root_prefix,
      )
      matched_cluster = next((c for c in clusters if _can_join_cluster(c, indexed)), None)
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


def merge_promoted_auto_fixes(
  surviving_auto: Sequence[Mapping[str, object]],
  promoted_auto: Sequence[Mapping[str, object]],
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> list[dict[str, object]]:
  """Fuse Stage-2 Arbiter promoted_auto_fixes into matching surviving Stage-1 auto_fix items."""
  if not promoted_auto:
    return [dict(item) for item in surviving_auto]

  root_prefix = f"{repo_root.resolve().as_posix().rstrip('/')}/"
  surviving_count = len(surviving_auto)
  clusters: list[list[_IndexedFinding]] = [
    [_index_finding(i - surviving_count, "", item, root_prefix, stage_tier=0)]
    for i, item in enumerate(surviving_auto)
  ]
  for promoted_index, prom_item in enumerate(promoted_auto):
    indexed = _index_finding(promoted_index, "", prom_item, root_prefix, stage_tier=1)
    matched_cluster = next((c for c in clusters if _can_join_cluster(c, indexed)), None)
    if matched_cluster is None:
      clusters.append([indexed])
    else:
      matched_cluster.append(indexed)
  merged = [_fuse_cluster(cluster) for cluster in clusters]
  merged.sort(key=_finding_sort_key)
  return merged


def normalize_repo_path(raw_file: str, repo_root: Path = DEFAULT_REPO_ROOT) -> str:
  """Normalize a file path (with optional :line[:col] suffix) to a repo-relative POSIX path."""
  root_prefix = f"{repo_root.resolve().as_posix().rstrip('/')}/"
  return _normalize_file_key(raw_file, root_prefix)


@dataclasses.dataclass(frozen=True)
class _IndexedFinding:
  lens_index: int
  stage_tier: int
  reviewer: str
  file_key: str
  line_start: int
  line_end: int
  norm_symbol: str
  symbol_tokens: frozenset[str]
  norm_title: str
  title_tokens: frozenset[str]
  defect_tokens: frozenset[str]
  raw: Mapping[str, object]


def _index_finding(
  lens_index: int,
  reviewer: str,
  finding: Mapping[str, object],
  root_prefix: str,
  *,
  stage_tier: int = 0,
) -> _IndexedFinding:
  file_key = _normalize_file_key(str(finding.get("file", "")), root_prefix)
  raw_start = int(cast("int", finding.get("line_start", 1)))
  raw_end = int(cast("int", finding.get("line_end", raw_start)))
  line_start = max(1, min(raw_start, raw_end))
  line_end = max(line_start, raw_start, raw_end)

  symbol = str(finding.get("symbol", "")).strip()
  norm_symbol = symbol.rsplit("::", 1)[-1].rsplit(".", 1)[-1].rstrip("_").lower()
  file_tokens = _tokenize(file_key)
  symbol_tokens = _tokenize(symbol) - file_tokens
  excluded = file_tokens | symbol_tokens

  title = str(finding.get("title", "")).strip()
  title_tokens = _tokenize(title) - file_tokens
  why = str(finding.get("why", ""))
  recommendation = str(finding.get("recommendation", ""))
  defect_tokens = _tokenize(f"{title} {why} {recommendation}") - excluded

  return _IndexedFinding(
    lens_index=lens_index,
    stage_tier=stage_tier,
    reviewer=reviewer,
    file_key=file_key,
    line_start=line_start,
    line_end=line_end,
    norm_symbol=norm_symbol,
    symbol_tokens=symbol_tokens,
    norm_title=title.lower(),
    title_tokens=title_tokens,
    defect_tokens=defect_tokens,
    raw=finding,
  )


def _normalize_file_key(raw_file: str, root_prefix: str) -> str:
  cleaned = _strip_line_column_suffix(raw_file.strip().replace("\\", "/"))
  if cleaned.lower().startswith(root_prefix.lower()):
    cleaned = cleaned[len(root_prefix) :]
  return cleaned.removeprefix("./").lstrip("/")


def _strip_line_column_suffix(value: str) -> str:
  result = value
  for _ in range(MAX_TRAILING_LOC_SEGMENTS):
    head, separator, tail = result.rpartition(":")
    if separator and head and tail.isascii() and tail.isdigit():
      result = head
    else:
      break
  return result


def _tokenize(text: str) -> frozenset[str]:
  tokens: set[str] = set()
  buffer: list[str] = []
  previous = ""
  for char in text:
    if not (char.isascii() and char.isalnum()):
      _emit_token(buffer, tokens)
      previous = ""
      continue
    if previous and (previous.islower() or previous.isdigit()) and char.isupper():
      _emit_token(buffer, tokens)
    buffer.append(char.lower())
    previous = char
  _emit_token(buffer, tokens)
  return frozenset(tokens)


def _emit_token(buffer: list[str], tokens: set[str]) -> None:
  if len(buffer) >= MIN_TOKEN_LENGTH:
    word = "".join(buffer)
    if word not in STOP_WORDS:
      tokens.add(word)
  buffer.clear()


def _can_join_cluster(
  cluster: Sequence[_IndexedFinding],
  candidate: _IndexedFinding,
) -> bool:
  if any(member.lens_index == candidate.lens_index for member in cluster):
    return False
  if not any(_are_duplicates(member, candidate) for member in cluster):
    return False
  conflicting = (
    [
      member
      for member in cluster
      if member.norm_symbol and member.norm_symbol != candidate.norm_symbol
    ]
    if candidate.norm_symbol
    else []
  )
  if not conflicting:
    return True
  return all(_are_distinct_symbol_duplicates(member, candidate) for member in conflicting)


def _are_duplicates(left: _IndexedFinding, right: _IndexedFinding) -> bool:
  if left.lens_index == right.lens_index or left.file_key != right.file_key:
    return False
  distinct_symbols = (
    bool(left.norm_symbol) and bool(right.norm_symbol) and left.norm_symbol != right.norm_symbol
  )
  if distinct_symbols:
    return _are_distinct_symbol_duplicates(left, right)
  if left.norm_title == right.norm_title or _mentions_specific_symbol(left, right):
    return True
  return (
    _are_direct_duplicates(left, right)
    or _has_containment(left.defect_tokens, right.defect_tokens)
    or _has_containment(left.title_tokens, right.title_tokens)
  )


def _are_distinct_symbol_duplicates(left: _IndexedFinding, right: _IndexedFinding) -> bool:
  if left.norm_title == right.norm_title:
    return True
  if _spans_are_close(left, right) and _has_containment(left.title_tokens, right.title_tokens):
    return True
  return _has_containment(
    left.title_tokens,
    right.title_tokens,
    min_shared=MIN_CROSS_SYMBOL_TITLE_TOKENS,
  )


def _mentions_specific_symbol(left: _IndexedFinding, right: _IndexedFinding) -> bool:
  if bool(left.norm_symbol) == bool(right.norm_symbol):
    return False
  non_empty = left if left.norm_symbol else right
  empty = right if left.norm_symbol else left
  return (
    bool(non_empty.symbol_tokens)
    and non_empty.symbol_tokens <= empty.title_tokens
    and len(left.defect_tokens & right.defect_tokens) >= MIN_SYMBOL_MENTION_DEFECT_TOKENS
  )


def _are_direct_duplicates(left: _IndexedFinding, right: _IndexedFinding) -> bool:
  min_shared = (
    MIN_SYMBOL_MENTION_DEFECT_TOKENS
    if left.raw.get("disposition") != right.raw.get("disposition")
    else 1
  )
  if len(left.defect_tokens & right.defect_tokens) < min_shared:
    return False
  same_symbol = bool(left.norm_symbol) and left.norm_symbol == right.norm_symbol
  return _spans_are_close(left, right) or same_symbol


def _spans_are_close(left: _IndexedFinding, right: _IndexedFinding) -> bool:
  gap = max(0, max(left.line_start, right.line_start) - min(left.line_end, right.line_end))
  max_len = max(left.line_end - left.line_start + 1, right.line_end - right.line_start + 1)
  return gap <= MAX_CLOSE_SPAN_GAP and max_len <= MAX_NARROW_SPAN_LINES


def _has_containment(
  left_tokens: frozenset[str],
  right_tokens: frozenset[str],
  *,
  min_shared: int = MIN_CONTAINMENT_SHARED_TOKENS,
) -> bool:
  shared = left_tokens & right_tokens
  if len(shared) < min_shared:
    return False
  min_tokens = min(len(left_tokens), len(right_tokens))
  return len(shared) * CONTAINMENT_DENOMINATOR >= min_tokens * CONTAINMENT_NUMERATOR


def _fuse_cluster(cluster: list[_IndexedFinding]) -> dict[str, object]:
  best = max(cluster, key=_representative_priority)
  reviewers = _collect_cluster_reviewers(cluster)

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

  line_start, line_end, symbol = _resolve_cluster_location(cluster, best)
  reachability = _resolve_cluster_reachability(cluster, best)
  recommendation = _resolve_cluster_recommendation(cluster, best)

  fused: dict[str, object] = {
    **best.raw,
    "file": best.file_key,
    "line_start": line_start,
    "line_end": line_end,
    "symbol": symbol,
    "reachability": reachability,
    "recommendation": recommendation,
    "disposition": disposition,
    "severity": best_severity,
    "reviewers": reviewers,
  }
  if alternatives:
    fused["alternatives"] = alternatives
  return fused


def _collect_cluster_reviewers(cluster: Sequence[_IndexedFinding]) -> list[str]:
  ordered: list[str] = []
  for member in sorted(cluster, key=lambda item: item.lens_index):
    raw_revs = member.raw.get("reviewers")
    if isinstance(raw_revs, Sequence) and not isinstance(raw_revs, (str, bytes)):
      for rev in cast("Sequence[object]", raw_revs):
        rev_str = str(rev).strip()
        if rev_str and rev_str not in ordered:
          ordered.append(rev_str)
    elif member.reviewer and member.reviewer not in ordered:
      ordered.append(member.reviewer)
  return ordered


def _resolve_cluster_location(
  cluster: Sequence[_IndexedFinding],
  best: _IndexedFinding,
) -> tuple[int, int, str]:
  raw_best_symbol = str(best.raw.get("symbol", "")).strip()
  anchor = (
    best
    if best.norm_symbol
    else max(
      (m for m in cluster if m.norm_symbol),
      key=_representative_priority,
      default=best,
    )
  )
  symbol = raw_best_symbol or str(anchor.raw.get("symbol", "")).strip()
  located = [m for m in cluster if m.norm_symbol] if anchor.norm_symbol else list(cluster)
  min_start = min(m.line_start for m in located)
  max_end = max(m.line_end for m in located)
  span_gap = max(0, max(m.line_start for m in located) - min(m.line_end for m in located))
  line_start, line_end = (
    (min_start, max_end) if span_gap <= MAX_HULL_MERGE_GAP else (anchor.line_start, anchor.line_end)
  )
  return line_start, line_end, symbol


def _resolve_cluster_reachability(
  cluster: Sequence[_IndexedFinding],
  best: _IndexedFinding,
) -> str:
  best_reach = str(best.raw.get("reachability", "")).strip()
  if best_reach:
    return best_reach
  donor = max(
    (m for m in cluster if str(m.raw.get("reachability", "")).strip()),
    key=_representative_priority,
    default=None,
  )
  return str(donor.raw.get("reachability", "")).strip() if donor is not None else ""


def _resolve_cluster_recommendation(
  cluster: Sequence[_IndexedFinding],
  best: _IndexedFinding,
) -> str:
  arbiter_donor = max(
    (m for m in cluster if m.stage_tier > 0 and str(m.raw.get("recommendation", "")).strip()),
    key=_representative_priority,
    default=None,
  )
  if arbiter_donor is not None:
    return str(arbiter_donor.raw.get("recommendation", "")).strip()
  return str(best.raw.get("recommendation", ""))


def _representative_priority(item: _IndexedFinding) -> tuple[int, int, int, int]:
  is_decision = 1 if item.raw.get("disposition") == "needs_decision" else 0
  severity_score = -SEVERITY_RANK.get(str(item.raw.get("severity", "low")), 3)
  detail_len = len(str(item.raw.get("reachability", ""))) + len(str(item.raw.get("why", "")))
  return (is_decision, severity_score, detail_len, -item.lens_index)


def _finding_sort_key(entry: Mapping[str, object]) -> tuple[int, str, int, str]:
  return (
    SEVERITY_RANK.get(str(entry.get("severity", "low")), 3),
    str(entry.get("file", "")),
    int(cast("int", entry.get("line_start", 1))),
    str(entry.get("title", "")),
  )
