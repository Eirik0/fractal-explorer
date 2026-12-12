"""Checklist-free Stage-1 Macro Critic and conditional Stage-2 Chief-Architect Arbiter."""

import dataclasses
import json
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import cast

from review_loop.deduplicate import normalize_repo_path
from review_loop.digest import StructuralDigest
from review_loop.git_diff import DEFAULT_REPO_ROOT, DiffBundle


MACRO_LENS_ID = "macro-architecture-trajectory"
MACRO_ROLE_TITLE = "Macro Critic [macro-architecture-trajectory]: Ontology, Trajectory, & Seams"
ARBITER_ROLE_TITLE = "Chief-Architect Arbiter: Cross-Tier Precedence & Materiality"

VALID_SCOPES = frozenset({"holistic", "step"})
FAST_STEP_MODELS = frozenset({"flash", "flash_lite"})
PROMOTE_TARGETS = ("none", "S0_test_or_lint", "struct_or_skill_invariant")

MIN_MULTI_COMMITS = 2
MIN_STRUCTURAL_SOURCE_FILES = 4
MAX_MACRO_CHALLENGES = 4
MAX_ARBITER_DECISIONS = 3
MIN_DECISION_ALTERNATIVES = 1
MAX_DECISION_ALTERNATIVES = 3
MIN_QUESTION_CHARS = 12
MAX_QUESTION_CHARS = 300
MIN_OPTION_CHARS = 3
MAX_OPTION_CHARS = 360
RECOMMENDED_CANONICAL = "(Recommended) "
RECOMMENDED_TAG_LOWER = "(recommended"
TRIVIAL_BINARY_ANSWERS = frozenset({"yes", "no"})
PAIRED_BUNDLING_REPLACEMENTS: tuple[tuple[str, str, str, str], ...] = (
  ("part 1", "part 2", "first", "second"),
  ("(1)", "(2)", "first", "second"),
  ("(a)", "(b)", "first", "second"),
)

STRUCTURAL_TRIGGER_PATTERNS: tuple[str, ...] = (
  "**/Cargo.toml",
  "**/package.json",
  "**/tsconfig*.json",
  "**/vite.config.ts",
  "justfile",
  "knip.json",
  "mise.toml",
  "pyproject.toml",
  "rust-toolchain.toml",
  "deny.toml",
  ".cargo/**",
  ".config/**",
  ".clippy.toml",
  ".ruff.toml",
  ".rustfmt.toml",
  ".tombi.toml",
  ".rumdl.toml",
  ".cspell.json",
  ".oxlintrc.json",
  ".oxfmtrc.json",
  ".htmlvalidate.json",
  ".htmlvalidateignore",
  ".stylelintrc.json",
  ".github/**",
  ".agents/**",
  "AGENTS.md",
  "*ROADMAP.md",
  "tools/ci/**",
  "tools/linters/**",
  "crates/fractal_state/**",
  "**/*api.ts",
  "**/api.ts",
)

_STR_FIELD: dict[str, object] = {"type": "string"}
_STR_LIST_FIELD: dict[str, object] = {"type": "array", "items": _STR_FIELD}
_SEVERITY_FIELD: dict[str, object] = {"type": "string", "enum": ["high", "medium", "low"]}
_QUESTION_FIELD: dict[str, object] = {
  "type": "string",
  "minLength": MIN_QUESTION_CHARS,
  "maxLength": MAX_QUESTION_CHARS,
}
_OPTION_FIELD: dict[str, object] = {
  "type": "string",
  "minLength": MIN_OPTION_CHARS,
  "maxLength": MAX_OPTION_CHARS,
}

MACRO_SCHEMA: dict[str, object] = {
  "type": "object",
  "properties": {
    "challenges": {
      "type": "array",
      "maxItems": MAX_MACRO_CHALLENGES,
      "items": {
        "type": "object",
        "properties": {
          "severity": _SEVERITY_FIELD,
          "scope": {"type": "array", "items": _STR_FIELD, "minItems": 1},
          "title": _STR_FIELD,
          "invariant_or_phase_collision": _STR_FIELD,
          "recommendation": _STR_FIELD,
          "alternatives": _STR_LIST_FIELD,
        },
        "required": [
          "severity",
          "scope",
          "title",
          "invariant_or_phase_collision",
          "recommendation",
          "alternatives",
        ],
      },
    },
  },
  "required": ["challenges"],
}

ARBITER_SCHEMA: dict[str, object] = {
  "type": "object",
  "properties": {
    "vetoed_ids": _STR_LIST_FIELD,
    "promoted_auto_fixes": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {"source_id": _STR_FIELD, "file": _STR_FIELD, "fix": _STR_FIELD},
        "required": ["source_id", "file", "fix"],
      },
    },
    "decisions": {
      "type": "array",
      "maxItems": MAX_ARBITER_DECISIONS,
      "items": {
        "type": "object",
        "properties": {
          "source_ids": {"type": "array", "items": _STR_FIELD, "minItems": 1},
          "depends_on": {"type": "array", "items": {"type": "integer", "minimum": 1}},
          "severity": _SEVERITY_FIELD,
          "file": _STR_FIELD,
          "related_files": _STR_LIST_FIELD,
          "symbol": _STR_FIELD,
          "title": _STR_FIELD,
          "question": _QUESTION_FIELD,
          "invariant_or_reachability": _STR_FIELD,
          "why": _STR_FIELD,
          "specimen": _STR_FIELD,
          "tradeoffs": _STR_FIELD,
          "recommendation": _OPTION_FIELD,
          "alternatives": {
            "type": "array",
            "items": _OPTION_FIELD,
            "minItems": MIN_DECISION_ALTERNATIVES,
            "maxItems": MAX_DECISION_ALTERNATIVES,
          },
          "promote_to": {"type": "string", "enum": list(PROMOTE_TARGETS)},
        },
        "required": [
          "source_ids",
          "depends_on",
          "severity",
          "file",
          "title",
          "question",
          "invariant_or_reachability",
          "why",
          "specimen",
          "tradeoffs",
          "recommendation",
          "alternatives",
          "promote_to",
        ],
      },
    },
    "architectural_notes": _STR_LIST_FIELD,
  },
  "required": ["vetoed_ids", "promoted_auto_fixes", "decisions", "architectural_notes"],
}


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


def resolve_review_scope(
  raw_scope: str,
  *,
  base_ref: str,
  model: str,
  prior_fixes: str,
  has_branch_commits: bool,
) -> str:
  """Resolve 'holistic' vs 'step' scope without conflating single-commit HEAD reviews with steps."""
  if raw_scope:
    if raw_scope not in VALID_SCOPES:
      msg = f"Invalid scope '{raw_scope}'; expected one of {sorted(VALID_SCOPES)}"
      raise ValueError(msg)
    return raw_scope
  if not prior_fixes and base_ref == "HEAD" and (model in FAST_STEP_MODELS or has_branch_commits):
    return "step"
  return "holistic"


def should_run_macro_critic(
  bundle: DiffBundle,
  digest: StructuralDigest,
  *,
  scope: str,
  prior_fixes: str,
) -> bool:
  """Determine whether Stage 1 should co-schedule the checklist-free Macro Critic in parallel."""
  if prior_fixes or scope != "holistic":
    return False
  source_count = sum(1 for fd in digest.file_deltas if fd.role in {"prod", "test"})
  has_topology_mutation = any(
    fd.label.endswith(("(added)", "(deleted)", "(untracked)"))
    or "(renamed from " in fd.label
    or "(copied from " in fd.label
    for fd in digest.file_deltas
    if fd.role in {"prod", "test"}
  )
  touches_structural_path = any(
    any(PurePosixPath(fd.path).full_match(pat) for pat in STRUCTURAL_TRIGGER_PATTERNS)
    for fd in digest.file_deltas
  )
  return (
    len(bundle.commit_subjects) >= MIN_MULTI_COMMITS
    or bool(digest.pub_signature_deltas)
    or source_count >= MIN_STRUCTURAL_SOURCE_FILES
    or has_topology_mutation
    or touches_structural_path
  )


def should_run_arbiter(
  stage1: Stage1Candidates,
  *,
  macro_active: bool,
) -> bool:
  """Determine whether Stage 2 should arbitrate findings and build Decision Brief packets."""
  return (macro_active and stage1.has_any()) or bool(stage1.needs_decision)


def build_macro_prompt(
  digest: StructuralDigest,
  *,
  user_goal: str,
  approved_decisions: str,
) -> str:
  """Build the checklist-free, zero-raw-diff Stage-1 Macro Critic prompt."""
  goal_block = f"\n## User Goal (Product / UX Outcome Only)\n{user_goal}\n" if user_goal else ""
  decisions_block = (
    "\n## User-Approved Architectural Decisions (Monotonic Ledger - Do Not Revisit)\n"
    f"{approved_decisions}\n"
    if approved_decisions
    else ""
  )
  return (
    f"You are the fresh-context **{MACRO_ROLE_TITLE}** reviewer for `fractal-explorer`.\n"
    "Operate as a root-cause, zero-base architectural and trajectory critic - NOT a "
    "line-by-line style/checklist linter "
    "(tactical lenses already check line-level bugs, formatting, and idioms).\n"
    "Follow `AGENTS.md` (already loaded in your system rules; never call `read_file` on "
    "`AGENTS.md` or `checklist.md`). "
    "Never call `run_command` (shell execution is disabled). Keep `read_file` calls <= 6 on "
    "high-signal structural seams.\n\n"
    "## Precedence Order & Subtractive Scope Bounds\n"
    "`S3 Explicit User Decisions > S0 Compiler/Tests > Hot-Path Mechanical Sympathy & "
    "Register Residency "
    "(AGENTS.md §1 & Law 2: Control vs. Hot Data Plane) > Single-Authority Minimalism (Law 3), "
    "Functional Core (Law 1), & "
    "ROADMAP Phase N+1..10 Fitness > Local DRY / SLAP / Textbook OOP`.\n"
    "- Never propose additive unprompted product features or speculative pre-1.0 "
    "backward-compatibility contortions.\n"
    '- Return `{"challenges": []}` when the branch skeleton is clean; emit at most `4` '
    "high-leverage challenges.\n"
    f"{goal_block}"
    f"{decisions_block}\n"
    "## Five Counterfactual Evaluation Axes\n"
    "1. **Domain Authority, Directionality, & Signature Ergonomics:** Verify single state "
    "ownership (`Law 3`, e.g. "
    "`SafeImage` owns pixel dimensions, never `CartesianSpace`), avoid contagious `&mut self` "
    "/ `<'a>` ripple where `!Sync` "
    "`Cell<T>` or value types suffice, and preserve flat register-resident inner loops "
    "(`AGENTS.md §1 & Law 2`).\n"
    "2. **`ROADMAP.md` `Phase N+1` Trajectory & Zero-Prod-Caller Pruning:** Flag "
    "runtime-agnostic orchestration stranded in a "
    "host crate needed by `Phase N+1`, or `Phase N+2+` scaffolding / exports whose only "
    "callers are unit tests.\n"
    "3. **Representation Minimalism & Deletion Test:** Challenge custom scripts, hooks, "
    "string-built templates, stateless "
    "wrapper classes, or 10+ per-site lint attributes where a declarative template, root "
    "config, macro, or native tool "
    "works.\n"
    "4. **Bilateral Contract Symmetry, Policy Blast Radius, & Aggregate CI Matrix:** Check "
    "`UI == Server` constant limits, "
    "config-scoped linter exemptions, and cross-workflow `.github/workflows/*.yaml` build "
    "duplication.\n"
    "5. **Multi-Crate Ergonomics, Anti-Metric-Gaming, & Commit-Seam Atomicity:** Flag flat "
    "`pub use` export soup, artificial "
    "directory sharding or multi-concern test monoliths (`>500` LoC), and commits mixing bulk "
    "moves with feature edits.\n\n"
    f"{digest.markdown}\n\n"
    "Return your structured result via `finish` matching the schema "
    '(`{"challenges": []}` if structurally clean).'
  )


def build_arbiter_prompt(
  candidates: Mapping[str, Mapping[str, object]],
  digest: StructuralDigest,
  *,
  user_goal: str,
  approved_decisions: str,
) -> str:
  """Build the Stage-2 Chief-Architect Arbiter prompt over compact Stage-1 candidate JSON."""
  goal_block = f"\n## User Goal\n{user_goal}\n" if user_goal else ""
  decisions_block = (
    f"\n## Approved Decisions (Do Not Re-Litigate)\n{approved_decisions}\n"
    if approved_decisions
    else ""
  )
  candidates_json = json.dumps(list(candidates.values()), indent=2)
  return (
    f"You are the **{ARBITER_ROLE_TITLE}** for `fractal-explorer`.\n"
    "Never call `run_command`. Keep `read_file` calls <= 6 (to break cross-tier conflicts and "
    "quote exact 2-6 line `specimen` blocks for surviving `decisions`). "
    "You MUST ground every item strictly in `source_ids` / `source_id` from Stage-1 Candidates "
    "below - never invent IDs.\n\n"
    "## Arbitration Precedence & 4-Gate Monotonic Materiality Floor\n"
    "`S3 Approved Decisions > S0 Compiler/Tests > Hot-Path Register Residency "
    "(AGENTS.md §1 & Law 2) > "
    "Single-Authority Minimalism (Law 3), Functional Core (Law 1), & Phase N+1 Trajectory > "
    "Tactical Local DRY/SLAP`.\n"
    "1. **Veto Regressions & Promote Dominated Fixes (`vetoed_ids`, `promoted_auto_fixes`):** "
    "Unmentioned `A*` items survive automatically in `auto_fix`. Veto any `A*` that leaks "
    "lower-stratum authority upward (`CartesianSpace::image_size()`), splits register-resident "
    "hot loops, adds lifetime sprawl, defends zero-prod-caller exports, lacks reachability, or "
    "polishes a file slated for macro deletion. Reclassify any `D*`/`M*` item strictly "
    "dominated by `S0..S2` laws (`<= 60` LoC, zero UX/scope/wire/dependency ambiguity) into "
    "`promoted_auto_fixes` (`0` user modals).\n"
    "2. **Enforce 4-Gate Materiality Floor & Causal Atomic Brief Packets (`decisions <= 3`):** "
    "Keep a `D*`/`M*` decision ONLY when genuine Pareto trade-offs remain on (A) concept/code "
    "deletion, (B) domain authority or hot-path design, (C) `Phase N+1` / bilateral contract / "
    "CI parity, or (D) commit-seam structure. Order `decisions` causally (`root -> child`, "
    "setting 1-based `depends_on` indices or `[]` for roots) and NEVER bundle orthogonal "
    "mechanisms or `Part 1 + Part 2` into one decision. For each decision, emit: single-line "
    "atomic `question` (`<= 260` chars, `1` `?`), `2-6` line `specimen` (code slice, target "
    "signature, or file-tree seam), proportional `tradeoffs` (concise honest prose stating why the "
    "recommendation wins, what it sacrifices, and when each alternative is preferable—never "
    "repetitive per-option Pros/Cons templates or trivial 10-40 LoC counts, backed by multi-lens "
    "Socratic critique: radical deletion/fatal-flaw, general solution vs local patch, provable vs "
    "taste, edge-case red-team, horizon split—flipping `recommendation` whenever a cleaner/more "
    "general design wins), single-line `(Recommended) `-prefixed `recommendation` (`<= 220` "
    "chars), `1..3` single-line `alternatives` (`<= 220` chars), and `promote_to`.\n"
    "3. **Synthesize `architectural_notes`:** Provide 1-3 concise bullets summarizing accepted "
    "design trade-offs or explicit `ROADMAP.md` deferrals for the human PR diff walkthrough.\n"
    f"{goal_block}"
    f"{decisions_block}\n"
    f"## Stage-1 Candidates ({len(candidates)})\n```json\n{candidates_json}\n```\n\n"
    f"{digest.markdown}\n\n"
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

  decision_entries: list[tuple[int, list[str], dict[str, object]]] = []
  raw_decisions = arbiter_result.get("decisions")
  if isinstance(raw_decisions, Sequence) and not isinstance(raw_decisions, str):
    for raw_idx, item in enumerate(cast("Sequence[object]", raw_decisions), start=1):
      if not isinstance(item, Mapping):
        continue
      dec_map = cast("Mapping[str, object]", item)
      raw_sources = dec_map.get("source_ids")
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
      normalized = _normalize_decision(dec_map, valid_sources, candidates, repo_root)
      if normalized is not None:
        decision_entries.append((raw_idx, valid_sources, normalized))

  kept_entries = decision_entries[:MAX_ARBITER_DECISIONS]
  raw_to_kept_pos = {raw_idx: pos for pos, (raw_idx, _, _) in enumerate(kept_entries, start=1)}
  absorbed_ids: set[str] = {sid for _, sources, _ in kept_entries for sid in sources}
  capped_decisions: list[dict[str, object]] = []
  for pos, (_, _, dec) in enumerate(kept_entries, start=1):
    raw_deps = dec.pop("_raw_depends_on", ())
    capped_decisions.append(
      {**dec, "depends_on": _remap_depends_on(raw_deps, raw_to_kept_pos, pos)}
    )

  surviving_auto = [
    dict(item)
    for idx, item in enumerate(stage1.auto_fix, 1)
    if f"A{idx}" not in vetoed_set and f"A{idx}" not in absorbed_ids
  ]
  promoted_auto = _extract_promoted_auto_fixes(
    arbiter_result.get("promoted_auto_fixes"),
    candidates,
    excluded_ids=vetoed_set | absorbed_ids,
    repo_root=repo_root,
  )

  raw_prior_notes = base_review_map.get("architectural_notes")
  prior_notes = (
    [str(n).strip() for n in cast("Sequence[object]", raw_prior_notes) if str(n).strip()]
    if isinstance(raw_prior_notes, Sequence) and not isinstance(raw_prior_notes, (str, bytes))
    else []
  )
  raw_notes = arbiter_result.get("architectural_notes")
  notes = (
    [str(n).strip() for n in cast("Sequence[object]", raw_notes) if str(n).strip()]
    if isinstance(raw_notes, Sequence) and not isinstance(raw_notes, (str, bytes))
    else []
  )
  enriched_map = {
    **base_review_map,
    "architectural_notes": list(dict.fromkeys([*prior_notes, *notes])),
  }
  return ArbitrationOutcome(
    auto_fix=[*surviving_auto, *promoted_auto],
    needs_decision=capped_decisions,
    review_map=enriched_map,
    vetoed_count=len(vetoed_set),
  )


def index_stage1_candidates(stage1: Stage1Candidates) -> dict[str, dict[str, object]]:
  """Assign deterministic A*, D*, and M* candidate IDs across Stage-1 findings."""
  indexed: dict[str, dict[str, object]] = {}
  for idx, item in enumerate(stage1.auto_fix, 1):
    indexed[f"A{idx}"] = {"id": f"A{idx}", "tier": "tactical_auto_fix", **item}
  for idx, item in enumerate(stage1.needs_decision, 1):
    indexed[f"D{idx}"] = {"id": f"D{idx}", "tier": "tactical_needs_decision", **item}
  for idx, item in enumerate(stage1.macro_challenges, 1):
    indexed[f"M{idx}"] = {"id": f"M{idx}", "tier": "macro_challenge", **item}
  return indexed


def _normalize_decision(
  raw_dec: Mapping[str, object],
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
  repo_root: Path,
) -> dict[str, object] | None:
  rec, rec_body = _canonicalize_recommendation(str(raw_dec.get("recommendation", "")))
  if not rec:
    return None
  alts = _sanitize_alternatives(raw_dec.get("alternatives"), rec_body, valid_sources, candidates)
  if not alts:
    return None

  file_key = normalize_repo_path(str(raw_dec.get("file", "")), repo_root)
  raw_related = raw_dec.get("related_files")
  related = (
    [
      normalize_repo_path(str(p), repo_root)
      for p in cast("Sequence[object]", raw_related)
      if str(p).strip()
    ]
    if isinstance(raw_related, Sequence) and not isinstance(raw_related, str)
    else []
  )
  reviewers = _collect_reviewers(valid_sources, candidates)
  line_start, line_end, inherited_symbol = _inherit_tactical_location(
    file_key, valid_sources, candidates, repo_root
  )
  symbol = str(raw_dec.get("symbol", "")).strip() or inherited_symbol
  title = " ".join(str(raw_dec.get("title", "")).split())
  question = _sanitize_question(str(raw_dec.get("question", "")), title, file_key)
  promote = str(raw_dec.get("promote_to", "none"))
  return {
    "_raw_depends_on": raw_dec.get("depends_on"),
    "disposition": "needs_decision",
    "severity": str(raw_dec.get("severity", "medium")),
    "file": file_key,
    "related_files": list(dict.fromkeys(p for p in related if p and p != file_key)),
    "line_start": line_start,
    "line_end": line_end,
    "symbol": symbol,
    "title": title,
    "question": question,
    "reachability": str(raw_dec.get("invariant_or_reachability", "")).strip(),
    "why": str(raw_dec.get("why", "")).strip(),
    "specimen": str(raw_dec.get("specimen", "")).strip(),
    "tradeoffs": str(raw_dec.get("tradeoffs", "")).strip(),
    "recommendation": rec,
    "alternatives": alts,
    "promote_to": promote if promote in PROMOTE_TARGETS else "none",
    "reviewers": reviewers,
  }


def _canonicalize_recommendation(raw_rec: str) -> tuple[str, str]:
  body = _strip_leading_recommended_tag(" ".join(raw_rec.split()))
  max_body = MAX_OPTION_CHARS - len(RECOMMENDED_CANONICAL)
  body = body[:max_body].rstrip()
  folded = body.lower()
  if len(body) < MIN_OPTION_CHARS or folded == "other" or folded.startswith(("other:", "other (")):
    return "", ""
  return f"{RECOMMENDED_CANONICAL}{body}", folded


def _sanitize_alternatives(
  raw_alts: object,
  rec_body_folded: str,
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
) -> list[str]:
  pool: list[object] = []
  if isinstance(raw_alts, Sequence) and not isinstance(raw_alts, (str, bytes)):
    pool.extend(cast("Sequence[object]", raw_alts))
  for sid in valid_sources:
    source_alts = candidates[sid].get("alternatives")
    if isinstance(source_alts, Sequence) and not isinstance(source_alts, (str, bytes)):
      pool.extend(cast("Sequence[object]", source_alts))

  seen_folded: set[str] = {rec_body_folded}
  cleaned: list[str] = []
  for item in pool:
    text = _strip_leading_recommended_tag(" ".join(str(item).split()))[:MAX_OPTION_CHARS].rstrip()
    folded = text.lower()
    if (
      len(text) < MIN_OPTION_CHARS
      or folded == "other"
      or folded.startswith((RECOMMENDED_TAG_LOWER, "other:", "other ("))
      or folded in seen_folded
    ):
      continue
    if rec_body_folded in TRIVIAL_BINARY_ANSWERS and folded in TRIVIAL_BINARY_ANSWERS:
      continue
    seen_folded.add(folded)
    cleaned.append(text)
    if len(cleaned) >= MAX_DECISION_ALTERNATIVES:
      break
  return cleaned


def _strip_leading_recommended_tag(text: str) -> str:
  trimmed = text.strip()
  lower = trimmed.lower()
  if lower.startswith(RECOMMENDED_TAG_LOWER):
    close_idx = trimmed.find(")")
    if close_idx > 0:
      return trimmed[close_idx + 1 :].lstrip(" :-—")
  if lower.startswith("recommended:"):
    return trimmed[len("recommended:") :].strip()
  return trimmed


def _sanitize_question(raw_question: str, title: str, file_key: str) -> str:
  base = " ".join(raw_question.split()) or (title if title.endswith("?") else f"{title}?")
  if len(base) < MIN_QUESTION_CHARS:
    base = f"Which approach should {file_key or 'this module'} use: {base}"
  for left, right, rep_left, rep_right in PAIRED_BUNDLING_REPLACEMENTS:
    while (
      _find_bundling_marker(base.lower(), left) >= 0
      and _find_bundling_marker(base.lower(), right) >= 0
    ):
      base = _replace_case_insensitive(
        _replace_case_insensitive(base, left, rep_left), right, rep_right
      )
  if len(base) > MAX_QUESTION_CHARS:
    base = f"{base[: MAX_QUESTION_CHARS - 1].rstrip(' ?;,.')}?"
  return _collapse_extra_interrogatives(base)


def _find_bundling_marker(lowered: str, marker: str) -> int:
  needs_word_boundary = marker[0].isalnum() and marker[-1].isalnum()
  start = 0
  while (pos := lowered.find(marker, start)) >= 0:
    if not needs_word_boundary:
      return pos
    before_ok = pos == 0 or not lowered[pos - 1].isalnum()
    end = pos + len(marker)
    after_ok = end == len(lowered) or not lowered[end].isalnum()
    if before_ok and after_ok:
      return pos
    start = pos + 1
  return -1


def _replace_case_insensitive(text: str, needle_lower: str, replacement: str) -> str:
  idx = _find_bundling_marker(text.lower(), needle_lower)
  if idx < 0:
    return text
  return f"{text[:idx]}{replacement}{text[idx + len(needle_lower) :]}"


def _collapse_extra_interrogatives(text: str) -> str:
  chars = list(text)
  seen_q = False
  idx = 0
  length = len(chars)
  while idx < length:
    if text[idx] == "`":
      tick_end = idx
      while tick_end < length and text[tick_end] == "`":
        tick_end += 1
      fence = text[idx:tick_end]
      close_idx = text.find(fence, tick_end)
      idx = tick_end if close_idx < 0 else close_idx + len(fence)
      continue
    if chars[idx] == "?":
      prev_ch = chars[idx - 1] if idx > 0 else ""
      next_ch = chars[idx + 1] if idx + 1 < length else ""
      if prev_ch != "?" and (not next_ch or next_ch.isspace() or next_ch in {")", "]", '"', "'"}):
        if seen_q:
          chars[idx] = "." if idx == length - 1 else ";"
        else:
          seen_q = True
    idx += 1
  return "".join(chars)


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
    src = candidates.get(sid)
    if src is None:
      continue
    seen_sources.add(sid)
    raw_file = str(item.get("file", "")).strip() or _candidate_primary_file(src)
    file_key = normalize_repo_path(raw_file, repo_root)
    line_start, line_end, symbol = _inherit_tactical_location(
      file_key, (sid,), candidates, repo_root
    )
    reach = str(src.get("reachability") or src.get("invariant_or_phase_collision") or "").strip()
    why = str(src.get("why") or src.get("invariant_or_phase_collision") or "").strip()
    promoted.append(
      {
        "disposition": "auto_fix",
        "severity": str(src.get("severity", "medium")),
        "file": file_key,
        "line_start": line_start,
        "line_end": line_end,
        "symbol": symbol,
        "title": str(src.get("title", "")).strip(),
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
    src_revs = candidates[sid].get("reviewers")
    if isinstance(src_revs, Sequence) and not isinstance(src_revs, str):
      for rev in cast("Sequence[object]", src_revs):
        if str(rev) not in reviewers:
          reviewers.append(str(rev))
    elif sid.startswith("M") and MACRO_ROLE_TITLE not in reviewers:
      reviewers.append(MACRO_ROLE_TITLE)
  return reviewers


def _remap_depends_on(
  raw_depends: object, raw_to_kept_pos: Mapping[int, int], decision_pos: int
) -> list[int]:
  if not isinstance(raw_depends, Sequence) or isinstance(raw_depends, (str, bytes)):
    return []
  deps: list[int] = []
  for val in cast("Sequence[object]", raw_depends):
    if isinstance(val, int) and not isinstance(val, bool):
      mapped = raw_to_kept_pos.get(val)
      if mapped is not None and 1 <= mapped < decision_pos and mapped not in deps:
        deps.append(mapped)
  return deps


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
