"""Conditional Stage-2 Chief-Architect Arbiter prompt builder and candidate projection."""

import dataclasses
import json
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop import schema
from review_loop.arbiter.macro import MACRO_ROLE_TITLE, format_round2_convergence_block
from review_loop.deduplicate import merge_promoted_auto_fixes, normalize_repo_path
from review_loop.digest import StructuralDigest
from review_loop.git_diff import DEFAULT_REPO_ROOT
from single_axis import (
  MAX_DECISION_OPTIONS,
  MAX_OPTION_LABEL_CHARS,
  MAX_QUESTION_CHARS,
  MIN_DECISION_OPTIONS,
  MIN_OPTION_CHARS,
  MIN_QUESTION_CHARS,
  RECOMMENDED_CANONICAL,
  TOSS_UP_CANONICAL,
  is_single_axis_modal_ready,
  strip_leading_recommended_tag,
)


ARBITER_ROLE_TITLE = "Chief-Architect Arbiter: Cross-Tier Precedence & Materiality"
_CONVICTION_LEVELS = ("strong", "lean", "toss_up")
_PROMOTE_TARGETS = ("none", "S0_test_or_lint", "struct_or_skill_invariant")
_RESOLUTION_MODES = ("single_axis_commit", "open_frame")
_MAX_ARBITER_DECISIONS = 3

_NON_EMPTY_STR_FIELD = schema.string_field(min_length=MIN_OPTION_CHARS)
_QUESTION_FIELD = schema.string_field(min_length=MIN_QUESTION_CHARS, max_length=MAX_QUESTION_CHARS)
_OPTION_LABEL_FIELD = schema.string_field(
  min_length=MIN_OPTION_CHARS, max_length=MAX_OPTION_LABEL_CHARS
)
_DECISION_OPTION_FIELD = schema.object_schema(
  {
    "label": _OPTION_LABEL_FIELD,
    "mechanics": _NON_EMPTY_STR_FIELD,
    "pros": _NON_EMPTY_STR_FIELD,
    "cons": _NON_EMPTY_STR_FIELD,
  },
  ("label", "mechanics", "pros", "cons"),
)

ARBITER_SCHEMA: dict[str, object] = schema.object_schema(
  {
    "vetoed_ids": schema.STR_LIST_FIELD,
    "promoted_auto_fixes": schema.array_field(
      schema.object_schema(
        {"source_id": schema.STR_FIELD, "file": schema.STR_FIELD, "fix": schema.STR_FIELD},
        ("source_id", "file", "fix"),
      )
    ),
    "decisions": schema.array_field(
      schema.object_schema(
        {
          "source_ids": schema.array_field(schema.STR_FIELD, min_items=1),
          "depends_on": schema.array_field(schema.POSITIVE_INT_FIELD),
          "resolution_mode": schema.enum_field(_RESOLUTION_MODES),
          "conviction": schema.enum_field(_CONVICTION_LEVELS),
          "severity": schema.SEVERITY_FIELD,
          "file": schema.STR_FIELD,
          "related_files": schema.STR_LIST_FIELD,
          "symbol": schema.STR_FIELD,
          "title": schema.STR_FIELD,
          "question": _QUESTION_FIELD,
          "invariant_or_reachability": schema.STR_FIELD,
          "why": schema.STR_FIELD,
          "specimen": schema.STR_FIELD,
          "options": schema.array_field(
            _DECISION_OPTION_FIELD,
            min_items=MIN_DECISION_OPTIONS,
            max_items=MAX_DECISION_OPTIONS,
          ),
          "promote_to": schema.enum_field(_PROMOTE_TARGETS),
        },
        (
          "source_ids",
          "depends_on",
          "resolution_mode",
          "conviction",
          "severity",
          "file",
          "title",
          "question",
          "invariant_or_reachability",
          "why",
          "specimen",
          "options",
          "promote_to",
        ),
      ),
      max_items=_MAX_ARBITER_DECISIONS,
    ),
    "architectural_notes": schema.STR_LIST_FIELD,
  },
  ("vetoed_ids", "promoted_auto_fixes", "decisions", "architectural_notes"),
)


@dataclasses.dataclass(frozen=True)
class Stage1Candidates:
  """Fused tactical findings and raw macro challenges produced by Stage 1."""

  auto_fix: Sequence[dict[str, object]]
  needs_decision: Sequence[dict[str, object]]
  macro_challenges: Sequence[Mapping[str, object]]

  def has_any(self) -> bool:
    """Return whether Stage 1 produced at least one tactical finding or macro challenge."""
    return bool(self.auto_fix or self.needs_decision or self.macro_challenges)


@dataclasses.dataclass(frozen=True)
class ArbitrationOutcome:
  """Filtered tactical auto_fix list, <= 3 consolidated needs_decision items, and review_map."""

  auto_fix: list[dict[str, object]]
  needs_decision: list[dict[str, object]]
  review_map: dict[str, object]
  vetoed_count: int


@dataclasses.dataclass(frozen=True)
class ArbiterDigestView:
  """Serialized Stage-0 digest and Round-2 delta metadata for Stage-2 arbitration."""

  markdown: str
  pass2_delta_markdown: str = ""


def should_run_arbiter(
  stage1: Stage1Candidates,
  *,
  macro_active: bool,
) -> bool:
  """Determine whether Stage 2 should arbitrate findings and build Decision Brief packets."""
  return (macro_active and stage1.has_any()) or bool(stage1.needs_decision)


def build_arbiter_prompt(
  candidates: Mapping[str, Mapping[str, object]],
  digest: StructuralDigest | ArbiterDigestView | str,
  *,
  user_goal: str,
  approved_decisions: str,
  prior_fixes: str = "",
) -> str:
  """Build the Stage-2 Chief-Architect Arbiter prompt over compact Stage-1 candidate JSON."""
  goal_block = f"\n## User Goal\n{user_goal}\n" if user_goal else ""
  decisions_block = (
    f"\n## Approved Decisions (Do Not Re-Litigate)\n{approved_decisions}\n"
    if approved_decisions
    else ""
  )
  digest_markdown = digest if isinstance(digest, str) else digest.markdown
  pass2_md = "" if isinstance(digest, str) else digest.pass2_delta_markdown
  round2_block = format_round2_convergence_block(prior_fixes, pass2_md)
  candidates_json = json.dumps(list(candidates.values()), indent=2)
  return (
    f"You are the **{ARBITER_ROLE_TITLE}** for this repository.\n"
    "Never call `run_command`. Keep `read_file` calls <= 6 (to break cross-tier conflicts and "
    "quote exact 2-6 line `specimen` blocks for surviving `decisions`). "
    "You MUST ground every item strictly in `source_ids` / `source_id` from Stage-1 Candidates "
    "below - never invent IDs.\n\n"
    "## Arbitration Precedence & 4-Gate Monotonic Materiality Floor\n"
    "`S3 Approved Decisions > S0 Static Verifiers/Tests > Hot-Path Register Residency "
    "(AGENTS.md §1 & Law 2) > "
    "Single-Authority Minimalism (Law 3), Functional Core (Law 1), & Phase N+1+ Trajectory > "
    "Tactical Local DRY/SLAP`.\n"
    "1. **Veto Regressions & Promote Dominated Fixes (`vetoed_ids`, `promoted_auto_fixes`):** "
    "Unmentioned `A*` items survive automatically in `auto_fix`. Veto any `A*` that leaks "
    "lower-stratum authority upward into pure core types, splits register-resident hot loops, "
    "adds lifetime sprawl, defends zero-prod-caller exports, lacks reachability, or polishes a "
    "file slated for deletion. Reclassify any `D*`/`M*` item strictly dominated by `S0..S2` "
    "laws (`<= 60` LoC, zero UX/scope/wire/config-carve-out/subsystem ambiguity) into "
    "`promoted_auto_fixes` (`0` user modals).\n"
    "2. **Enforce 4-Gate Materiality Floor, Mode Routing, & Unified `options` Brief Packets "
    "(`decisions <= 3`):** Keep a `D*`/`M*` decision ONLY when genuine Pareto trade-offs remain "
    "on (A) concept/code deletion or `S0`/`S2` in-house subsystem generality vs. tactical patch "
    "(keeping `S1` zero-bloat while favoring clean zero-dep declarative `S0`/`S2` engines over "
    "brittle globs/patches), (B) domain authority or hot-path design, (C) `Phase N+1+` / "
    "bilateral contract / CI parity, or (D) commit-seam structure.\n"
    "   - Order `decisions` causally (`root -> child`, 1-based `depends_on` or `[]` for roots) "
    "and NEVER bundle orthogonal axes, `;`-chained clauses, `2x2` matrices, or `Part 1 + Part 2` "
    "into one decision—split distinct axes into separate `decisions` entries.\n"
    "   - Set `resolution_mode` to `'open_frame'` whenever multiple coupled axes or open "
    "abstraction boundaries require decomposing into sequential 1-axis steps before invoking "
    "`ask_question`, and `'single_axis_commit'` when the frame is already closed onto 1 pure "
    "axis ready for a verbatim single-choice dialog (`question <= 260` chars with `1` `?`).\n"
    "   - Populate `options` (`2..4` entries, where `options[0]` is your recommended choice and "
    "`options[1:]` are the distinct alternatives): give each entry a concise single-line `label` "
    "(`<= 220` chars, without `'Other'`), concrete operational `mechanics`, substantive `pros`, "
    "and substantive `cons` (evaluating steady-state simplicity rather than one-time diff size, "
    "and placing whichever candidate wins at `options[0]` with its real trade-off stated "
    "directly in `options[0].cons`), set `conviction` to `'strong'`, `'lean'`, or `'toss_up'` "
    "(use `'toss_up'` strictly for genuine 50/50 ties where `options[0]` is only a default), "
    "plus a `2-6` line verbatim `specimen` when code/config syntax clarifies the fork "
    '(`""` on commit-seam or whole-branch forks), and `promote_to`.\n'
    "3. **Synthesize `architectural_notes`:** Provide 1-3 concise bullets summarizing accepted "
    "design trade-offs or explicit roadmap deferrals for the human PR diff walkthrough.\n"
    f"{goal_block}"
    f"{decisions_block}"
    f"{round2_block}\n"
    f"## Stage-1 Candidates ({len(candidates)})\n```json\n{candidates_json}\n```\n\n"
    f"{digest_markdown}\n\n"
    "Return your structured arbitration result via `finish`."
  )


def apply_arbitration(
  stage1: Stage1Candidates,
  arbiter_result: Mapping[str, object],
  *,
  base_review_map: Mapping[str, object],
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> ArbitrationOutcome:
  """Project Arbiter output over valid Stage-1 candidate IDs and enrich review_map."""
  candidates = index_stage1_candidates(stage1)
  raw_vetoed = arbiter_result.get("vetoed_ids")
  vetoed_set: set[str] = (
    {str(v).strip() for v in cast("Sequence[object]", raw_vetoed) if str(v).strip() in candidates}
    if isinstance(raw_vetoed, Sequence) and not isinstance(raw_vetoed, str)
    else set()
  )

  decision_entries = _collect_valid_decisions(
    arbiter_result.get("decisions"), candidates, vetoed_set, repo_root
  )
  kept_entries = decision_entries[:_MAX_ARBITER_DECISIONS]
  raw_to_kept_position = {
    raw_index: position for position, (raw_index, _, _) in enumerate(kept_entries, start=1)
  }
  absorbed_ids: set[str] = {sid for _, sources, _ in kept_entries for sid in sources}
  capped_decisions: list[dict[str, object]] = []
  for position, (_, _, decision) in enumerate(kept_entries, start=1):
    raw_deps = decision.pop("_raw_depends_on", ())
    capped_decisions.append(
      {**decision, "depends_on": _remap_depends_on(raw_deps, raw_to_kept_position, position)}
    )

  surviving_auto = [
    dict(item)
    for i, item in enumerate(stage1.auto_fix, 1)
    if f"A{i}" not in vetoed_set and f"A{i}" not in absorbed_ids
  ]
  promoted_auto = _extract_promoted_auto_fixes(
    arbiter_result.get("promoted_auto_fixes"),
    candidates,
    excluded_ids=vetoed_set | absorbed_ids,
    repo_root=repo_root,
  )

  enriched_map = _merge_architectural_notes(
    base_review_map, arbiter_result.get("architectural_notes")
  )
  return ArbitrationOutcome(
    auto_fix=merge_promoted_auto_fixes(surviving_auto, promoted_auto, repo_root=repo_root),
    needs_decision=capped_decisions,
    review_map=enriched_map,
    vetoed_count=len(vetoed_set),
  )


def index_stage1_candidates(stage1: Stage1Candidates) -> dict[str, dict[str, object]]:
  """Assign deterministic A*, D*, and M* candidate IDs across Stage-1 findings."""
  indexed: dict[str, dict[str, object]] = {}
  for i, item in enumerate(stage1.auto_fix, 1):
    indexed[f"A{i}"] = {"id": f"A{i}", "tier": "tactical_auto_fix", **item}
  for i, item in enumerate(stage1.needs_decision, 1):
    indexed[f"D{i}"] = {"id": f"D{i}", "tier": "tactical_needs_decision", **item}
  for i, item in enumerate(stage1.macro_challenges, 1):
    indexed[f"M{i}"] = {"id": f"M{i}", "tier": "macro_challenge", **item}
  return indexed


@dataclasses.dataclass(frozen=True)
class _ParsedOption:
  body: str
  folded: str
  mechanics: str
  pros: str
  cons: str

  def has_complete_tradeoffs(self) -> bool:
    return (
      len(self.mechanics) >= MIN_OPTION_CHARS
      and len(self.pros) >= MIN_OPTION_CHARS
      and len(self.cons) >= MIN_OPTION_CHARS
    )


def _collect_valid_decisions(
  raw_decisions: object,
  candidates: Mapping[str, Mapping[str, object]],
  vetoed_set: set[str],
  repo_root: Path,
) -> list[tuple[int, list[str], dict[str, object]]]:
  if not isinstance(raw_decisions, Sequence) or isinstance(raw_decisions, str):
    return []
  decision_entries: list[tuple[int, list[str], dict[str, object]]] = []
  for raw_index, item in enumerate(cast("Sequence[object]", raw_decisions), start=1):
    if not isinstance(item, Mapping):
      continue
    decision_map = cast("Mapping[str, object]", item)
    raw_sources = decision_map.get("source_ids")
    valid_sources = (
      [
        str(s).strip()
        for s in cast("Sequence[object]", raw_sources)
        if str(s).strip() in candidates and str(s).strip() not in vetoed_set
      ]
      if isinstance(raw_sources, Sequence) and not isinstance(raw_sources, str)
      else []
    )
    if not valid_sources:
      continue
    normalized = _normalize_decision(decision_map, valid_sources, candidates, repo_root)
    if normalized is not None:
      decision_entries.append((raw_index, valid_sources, normalized))
  return decision_entries


def _normalize_decision(
  raw_decision: Mapping[str, object],
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
  repo_root: Path,
) -> dict[str, object] | None:
  parsed_options = _parse_decision_options(raw_decision.get("options"))
  if not parsed_options:
    return None
  raw_conviction = str(raw_decision.get("conviction", "lean")).strip().lower()
  conviction = raw_conviction if raw_conviction in _CONVICTION_LEVELS else "lean"
  leading_prefix = TOSS_UP_CANONICAL if conviction == "toss_up" else RECOMMENDED_CANONICAL
  rec = f"{leading_prefix}{parsed_options[0].body}"
  alts, used_fallback = _resolve_alternatives(parsed_options, valid_sources, candidates)
  if not alts:
    return None

  file_key = normalize_repo_path(str(raw_decision.get("file", "")), repo_root)
  related = _normalize_related_files(raw_decision.get("related_files"), file_key, repo_root)
  reviewers = _collect_reviewers(valid_sources, candidates)
  line_start, line_end, inherited_symbol = _inherit_tactical_location(
    file_key, valid_sources, candidates, repo_root
  )
  symbol = str(raw_decision.get("symbol", "")).strip() or inherited_symbol
  title = " ".join(str(raw_decision.get("title", "")).split())
  question = _clean_question(str(raw_decision.get("question", "")), title, file_key)
  tradeoffs_complete = not used_fallback and all(
    option.has_complete_tradeoffs() for option in parsed_options
  )
  option_tradeoffs = [
    {
      "option": rec if i == 0 else option.body,
      "mechanics": option.mechanics,
      "pros": option.pros,
      "cons": option.cons,
    }
    for i, option in enumerate(parsed_options)
    if option.has_complete_tradeoffs()
  ]
  raw_mode = str(raw_decision.get("resolution_mode", "single_axis_commit")).strip()
  resolution_mode = (
    "single_axis_commit"
    if (
      raw_mode == "single_axis_commit"
      and tradeoffs_complete
      and is_single_axis_modal_ready(question, [rec, *alts])
    )
    else "open_frame"
  )
  promote = str(raw_decision.get("promote_to", "none"))
  return {
    "_raw_depends_on": raw_decision.get("depends_on"),
    "disposition": "needs_decision",
    "resolution_mode": resolution_mode,
    "conviction": conviction,
    "severity": str(raw_decision.get("severity", "medium")),
    "file": file_key,
    "related_files": related,
    "line_start": line_start,
    "line_end": line_end,
    "symbol": symbol,
    "title": title,
    "question": question,
    "reachability": str(raw_decision.get("invariant_or_reachability", "")).strip(),
    "why": str(raw_decision.get("why", "")).strip(),
    "specimen": str(raw_decision.get("specimen", "")).strip(),
    "option_tradeoffs": option_tradeoffs,
    "recommendation": rec,
    "alternatives": alts,
    "promote_to": promote if promote in _PROMOTE_TARGETS else "none",
    "reviewers": reviewers,
  }


def _parse_decision_options(raw_options: object) -> list[_ParsedOption]:
  if not isinstance(raw_options, Sequence) or isinstance(raw_options, (str, bytes)):
    return []
  parsed: list[_ParsedOption] = []
  seen_folded: set[str] = set()
  for entry in cast("Sequence[object]", raw_options):
    if not isinstance(entry, Mapping):
      continue
    item = cast("Mapping[str, object]", entry)
    body = strip_leading_recommended_tag(" ".join(str(item.get("label", "")).split()))
    folded = body.lower()
    if (
      len(body) < MIN_OPTION_CHARS
      or folded == "other"
      or folded.startswith(("other:", "other ("))
      or folded in seen_folded
    ):
      continue
    seen_folded.add(folded)
    parsed.append(
      _ParsedOption(
        body=body,
        folded=folded,
        mechanics=" ".join(str(item.get("mechanics", "")).split()),
        pros=" ".join(str(item.get("pros", "")).split()),
        cons=" ".join(str(item.get("cons", "")).split()),
      )
    )
    if len(parsed) >= MAX_DECISION_OPTIONS:
      break
  return parsed


def _resolve_alternatives(
  parsed_options: Sequence[_ParsedOption],
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
) -> tuple[list[str], bool]:
  primary = [option.body for option in parsed_options[1:]]
  if primary:
    return primary, False

  seen_folded: set[str] = {parsed_options[0].folded}
  fallback: list[str] = []
  for sid in valid_sources:
    source_alts = candidates[sid].get("alternatives")
    if not isinstance(source_alts, Sequence) or isinstance(source_alts, (str, bytes)):
      continue
    for item in cast("Sequence[object]", source_alts):
      body = strip_leading_recommended_tag(" ".join(str(item).split()))
      folded = body.lower()
      if (
        len(body) < MIN_OPTION_CHARS
        or folded == "other"
        or folded.startswith(("other:", "other ("))
        or folded in seen_folded
      ):
        continue
      seen_folded.add(folded)
      fallback.append(body)
      if len(fallback) >= MAX_DECISION_OPTIONS - 1:
        return fallback, True
  return fallback, True


def _normalize_related_files(raw_related: object, file_key: str, repo_root: Path) -> list[str]:
  if not isinstance(raw_related, Sequence) or isinstance(raw_related, str):
    return []
  normalized = [
    normalize_repo_path(str(p), repo_root)
    for p in cast("Sequence[object]", raw_related)
    if str(p).strip()
  ]
  return list(dict.fromkeys(p for p in normalized if p and p != file_key))


def _clean_question(raw_question: str, title: str, file_key: str) -> str:
  base = " ".join(raw_question.split()) or (title if title.endswith("?") else f"{title}?")
  if len(base) < MIN_QUESTION_CHARS:
    clean_file = " ".join(file_key.split())
    return f"Which approach should {clean_file or 'this module'} use: {base}"
  return base


def _extract_promoted_auto_fixes(
  raw_promoted: object,
  candidates: Mapping[str, Mapping[str, object]],
  *,
  excluded_ids: set[str],
  repo_root: Path,
) -> list[dict[str, object]]:
  if not isinstance(raw_promoted, Sequence) or isinstance(raw_promoted, str):
    return []
  promoted: list[dict[str, object]] = []
  seen_sources: set[str] = set()
  for entry in cast("Sequence[object]", raw_promoted):
    if not isinstance(entry, Mapping):
      continue
    item = cast("Mapping[str, object]", entry)
    sid = str(item.get("source_id", "")).strip()
    fix = str(item.get("fix", "")).strip()
    if (
      not sid
      or not fix
      or sid in seen_sources
      or sid in excluded_ids
      or not sid.startswith(("D", "M"))
    ):
      continue
    source = candidates.get(sid)
    if source is None:
      continue
    seen_sources.add(sid)
    raw_file = str(item.get("file", "")).strip() or _candidate_primary_file(source)
    file_key = normalize_repo_path(raw_file, repo_root)
    line_start, line_end, symbol = _inherit_tactical_location(
      file_key, (sid,), candidates, repo_root
    )
    reach = str(source.get("reachability") or "").strip()
    why = str(source.get("why") or source.get("invariant_or_phase_collision") or "").strip()
    promoted.append(
      {
        "disposition": "auto_fix",
        "severity": str(source.get("severity", "medium")),
        "file": file_key,
        "line_start": line_start,
        "line_end": line_end,
        "symbol": symbol,
        "title": str(source.get("title", "")).strip(),
        "reachability": reach,
        "why": why,
        "recommendation": fix,
        "reviewers": _collect_reviewers((sid,), candidates),
      }
    )
  return promoted


def _candidate_primary_file(candidate: Mapping[str, object]) -> str:
  direct = str(candidate.get("file", "")).strip()
  if direct:
    return direct
  scope = candidate.get("scope")
  if isinstance(scope, Sequence) and not isinstance(scope, str) and scope:
    return str(cast("Sequence[object]", scope)[0]).strip()
  return ""


def _collect_reviewers(
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
) -> list[str]:
  reviewers: list[str] = [ARBITER_ROLE_TITLE]
  for sid in valid_sources:
    source_reviewers = candidates[sid].get("reviewers")
    if isinstance(source_reviewers, Sequence) and not isinstance(source_reviewers, str):
      for rev in cast("Sequence[object]", source_reviewers):
        if str(rev) not in reviewers:
          reviewers.append(str(rev))
    elif sid.startswith("M") and MACRO_ROLE_TITLE not in reviewers:
      reviewers.append(MACRO_ROLE_TITLE)
  return reviewers


def _remap_depends_on(
  raw_depends: object, raw_to_kept_position: Mapping[int, int], decision_position: int
) -> list[int]:
  if not isinstance(raw_depends, Sequence) or isinstance(raw_depends, (str, bytes)):
    return []
  deps: list[int] = []
  for value in cast("Sequence[object]", raw_depends):
    if isinstance(value, int) and not isinstance(value, bool):
      mapped = raw_to_kept_position.get(value)
      if mapped is not None and 1 <= mapped < decision_position and mapped not in deps:
        deps.append(mapped)
  return deps


def _merge_architectural_notes(
  base_review_map: Mapping[str, object],
  raw_arbiter_notes: object,
) -> dict[str, object]:
  raw_prior_notes = base_review_map.get("architectural_notes")
  prior_notes = (
    [str(n).strip() for n in cast("Sequence[object]", raw_prior_notes) if str(n).strip()]
    if isinstance(raw_prior_notes, Sequence) and not isinstance(raw_prior_notes, (str, bytes))
    else []
  )
  notes = (
    [str(n).strip() for n in cast("Sequence[object]", raw_arbiter_notes) if str(n).strip()]
    if isinstance(raw_arbiter_notes, Sequence) and not isinstance(raw_arbiter_notes, (str, bytes))
    else []
  )
  return {
    **base_review_map,
    "architectural_notes": list(dict.fromkeys([*prior_notes, *notes])),
  }


def _inherit_tactical_location(
  file_key: str,
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
  repo_root: Path,
) -> tuple[int, int, str]:
  tactical = [candidates[sid] for sid in valid_sources if sid.startswith(("A", "D"))]
  chosen = next(
    (c for c in tactical if normalize_repo_path(str(c.get("file", "")), repo_root) == file_key),
    None,
  )
  if chosen is None:
    return 1, 1, ""
  start = max(1, int(cast("int", chosen.get("line_start", 1))))
  end = max(start, int(cast("int", chosen.get("line_end", start))))
  return start, end, str(chosen.get("symbol", "")).strip()
