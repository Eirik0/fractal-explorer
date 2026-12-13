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
RESOLUTION_MODES = ("single_axis_commit", "open_frame")

MIN_MULTI_COMMITS = 2
MIN_STRUCTURAL_SOURCE_FILES = 4
MAX_MACRO_CHALLENGES = 4
MAX_ARBITER_DECISIONS = 3
MIN_DECISION_OPTIONS = 2
MAX_DECISION_OPTIONS = 4
MIN_CARTESIAN_OPTIONS = 4
MIN_CARTESIAN_AXES = 2
MIN_QUESTION_CHARS = 12
MAX_QUESTION_CHARS = 260
MIN_OPTION_CHARS = 3
MAX_OPTION_CHARS = 240
MAX_QUESTION_INTERROGATIVES = 1

RECOMMENDED_CANONICAL = "(Recommended) "
RECOMMENDED_TAG_LOWER = "(recommended"
MAX_OPTION_LABEL_CHARS = MAX_OPTION_CHARS - len(RECOMMENDED_CANONICAL)
TRIVIAL_BINARY_ANSWERS = frozenset({"yes", "no"})
PAIRED_BUNDLING_MARKERS: tuple[tuple[str, str], ...] = (
  ("part 1", "part 2"),
  ("(1)", "(2)"),
  ("(a)", "(b)"),
  ("[1]", "[2]"),
)
CARTESIAN_DELIMITERS: tuple[str, ...] = (" + ", " / ", " \u2014 ", " - ", " | ")
MARKER_BOUNDARY_PUNCTUATION = frozenset({":", ";", ","})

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
  "docs/plans/**",
  "**/*roadmap.md",
  "tools/ci/**",
  "tools/linters/**",
  "crates/fractal_state/**",
  "**/*api.ts",
  "**/api.ts",
)

_STR_FIELD: dict[str, object] = {"type": "string"}
_NON_EMPTY_STR_FIELD: dict[str, object] = {"type": "string", "minLength": MIN_OPTION_CHARS}
_STR_LIST_FIELD: dict[str, object] = {"type": "array", "items": _STR_FIELD}
_SEVERITY_FIELD: dict[str, object] = {"type": "string", "enum": ["high", "medium", "low"]}
_QUESTION_FIELD: dict[str, object] = {
  "type": "string",
  "minLength": MIN_QUESTION_CHARS,
  "maxLength": MAX_QUESTION_CHARS,
}
_OPTION_LABEL_FIELD: dict[str, object] = {
  "type": "string",
  "minLength": MIN_OPTION_CHARS,
  "maxLength": MAX_OPTION_LABEL_CHARS,
}
_DECISION_OPTION_FIELD: dict[str, object] = {
  "type": "object",
  "properties": {
    "label": _OPTION_LABEL_FIELD,
    "mechanics": _NON_EMPTY_STR_FIELD,
    "pros": _NON_EMPTY_STR_FIELD,
    "cons": _NON_EMPTY_STR_FIELD,
  },
  "required": ["label", "mechanics", "pros", "cons"],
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
          "resolution_mode": {"type": "string", "enum": list(RESOLUTION_MODES)},
          "severity": _SEVERITY_FIELD,
          "file": _STR_FIELD,
          "related_files": _STR_LIST_FIELD,
          "symbol": _STR_FIELD,
          "title": _STR_FIELD,
          "question": _QUESTION_FIELD,
          "invariant_or_reachability": _STR_FIELD,
          "why": _STR_FIELD,
          "specimen": _STR_FIELD,
          "options": {
            "type": "array",
            "items": _DECISION_OPTION_FIELD,
            "minItems": MIN_DECISION_OPTIONS,
            "maxItems": MAX_DECISION_OPTIONS,
          },
          "recommendation_sacrifice": _NON_EMPTY_STR_FIELD,
          "promote_to": {"type": "string", "enum": list(PROMOTE_TARGETS)},
        },
        "required": [
          "source_ids",
          "depends_on",
          "resolution_mode",
          "severity",
          "file",
          "title",
          "question",
          "invariant_or_reachability",
          "why",
          "specimen",
          "options",
          "recommendation_sacrifice",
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
    f"You are the fresh-context **{MACRO_ROLE_TITLE}** reviewer for this repository.\n"
    "Operate as a root-cause, zero-base architectural and trajectory critic - NOT a "
    "line-by-line style/checklist linter "
    "(tactical lenses already check line-level bugs, formatting, and idioms).\n"
    "Follow `AGENTS.md` (already loaded in your system rules; never call `read_file` on "
    "`AGENTS.md` or `checklist.md`). "
    "Never call `run_command` (shell execution is disabled). Keep `read_file` calls <= 6 on "
    "high-signal structural seams.\n\n"
    "## Precedence Order & Subtractive Scope Bounds\n"
    "`S3 Explicit User Decisions > S0 Static Verifiers/Tests > Hot-Path Mechanical Sympathy & "
    "Register Residency "
    "(AGENTS.md §1 & Law 2: Control vs. Hot Data Plane) > Single-Authority Minimalism (Law 3), "
    "Functional Core (Law 1), & "
    "Roadmap Phase N+1+ Fitness > Local DRY / SLAP / Textbook OOP`.\n"
    "- Never propose additive unprompted product features or speculative pre-1.0 "
    "backward-compatibility contortions.\n"
    "- Keep every challenge strictly unbundled on 1 primary architectural seam—never bundle "
    "unrelated CI, lint, or refactor riders into one challenge.\n"
    '- Return `{"challenges": []}` when the branch skeleton is clean; emit at most `4` '
    "high-leverage challenges.\n"
    f"{goal_block}"
    f"{decisions_block}\n"
    "## Five Counterfactual Evaluation Axes\n"
    "1. **Domain Authority, Directionality, & Signature Ergonomics:** Verify single state "
    "ownership (`Law 3`: keep authoritative state in one owner rather than leaking upward into "
    "pure math/geometry types), avoid contagious `&mut self` / `<'a>` ripple where `!Sync` "
    "`Cell<T>` or value types suffice, and preserve flat register-resident inner loops "
    "(`AGENTS.md §1 & Law 2`).\n"
    "2. **Roadmap `Phase N+1+` Trajectory & Zero-Prod-Caller Pruning:** Flag runtime-agnostic "
    "orchestration stranded in a host package needed by upcoming phases, or speculative "
    "scaffolding / exports whose only callers are unit tests.\n"
    "3. **Stratified Minimalism (`S1` Zero-Bloat vs. `S0`/`S2` Reusable In-House Engines):** "
    "In `S1` shipping runtime, challenge speculative wrappers or abstractions where flat data "
    "or native language features suffice. In `S0`/`S2` verification, CI, and agentic tooling, "
    "challenge fragile path-glob soup, regex patches, or external bloat whenever a clean, "
    "zero-dependency, repo-agnostic declarative subsystem solves the root problem generally.\n"
    "4. **Bilateral Contract Symmetry, Policy Blast Radius, & Aggregate CI Matrix:** Check "
    "cross-boundary constant/schema parity, repo-wide linter symmetry across strata, and "
    "cross-workflow `.github/workflows/*.yaml` build duplication.\n"
    "5. **Multi-Package Ergonomics, Anti-Metric-Gaming, & Commit-Seam Atomicity:** Flag flat "
    "`pub use` export soup, artificial directory sharding or multi-concern test monoliths "
    "(`>500` LoC), and commits mixing bulk moves with feature edits.\n\n"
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
    "   - Set `resolution_mode` to `'open_frame'` whenever the abstraction layer, subsystem "
    "ontology, or underlying architectural assumption is open (requiring Phase 1 plain-text "
    "dialogue), and `'single_axis_commit'` when the frame is closed onto 1 pure axis ready for "
    "a direct single-choice dialog (`question <= 260` chars with `1` `?`).\n"
    "   - Populate `options` (`2..4` entries, where `options[0]` is your recommended choice and "
    "`options[1:]` are the distinct alternatives): give each entry a concise single-line `label` "
    "(`<= 220` chars, without `'Other'`), concrete operational `mechanics`, substantive `pros`, "
    "and substantive `cons` (evaluating steady-state simplicity rather than one-time diff size, "
    "and placing whichever candidate wins at `options[0]`), plus non-empty "
    "`recommendation_sacrifice`, `2-6` line `specimen`, and `promote_to`.\n"
    "3. **Synthesize `architectural_notes`:** Provide 1-3 concise bullets summarizing accepted "
    "design trade-offs or explicit roadmap deferrals for the human PR diff walkthrough.\n"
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

  decision_entries = _collect_valid_decisions(
    arbiter_result.get("decisions"), candidates, vetoed_set, repo_root
  )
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

  enriched_map = _merge_architectural_notes(
    base_review_map, arbiter_result.get("architectural_notes")
  )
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
  return decision_entries


def _normalize_decision(
  raw_dec: Mapping[str, object],
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
  repo_root: Path,
) -> dict[str, object] | None:
  parsed_opts = _parse_decision_options(raw_dec.get("options"))
  if not parsed_opts:
    return None
  rec = f"{RECOMMENDED_CANONICAL}{parsed_opts[0].body}"
  alts, used_fallback = _resolve_alternatives(parsed_opts, valid_sources, candidates)
  if not alts:
    return None

  file_key = normalize_repo_path(str(raw_dec.get("file", "")), repo_root)
  related = _normalize_related_files(raw_dec.get("related_files"), file_key, repo_root)
  reviewers = _collect_reviewers(valid_sources, candidates)
  line_start, line_end, inherited_symbol = _inherit_tactical_location(
    file_key, valid_sources, candidates, repo_root
  )
  symbol = str(raw_dec.get("symbol", "")).strip() or inherited_symbol
  title = " ".join(str(raw_dec.get("title", "")).split())
  question = _clean_question(str(raw_dec.get("question", "")), title, file_key)
  sacrifice = " ".join(str(raw_dec.get("recommendation_sacrifice", "")).split())
  tradeoffs_complete = not used_fallback and all(
    opt.has_complete_tradeoffs() for opt in parsed_opts
  )
  option_tradeoffs = [
    {
      "option": rec if idx == 0 else opt.body,
      "mechanics": opt.mechanics,
      "pros": opt.pros,
      "cons": opt.cons,
    }
    for idx, opt in enumerate(parsed_opts)
    if opt.has_complete_tradeoffs()
  ]
  raw_mode = str(raw_dec.get("resolution_mode", "single_axis_commit")).strip()
  resolution_mode = (
    "single_axis_commit"
    if (
      raw_mode == "single_axis_commit"
      and tradeoffs_complete
      and len(sacrifice) >= MIN_OPTION_CHARS
      and _is_single_axis_modal_ready(question, [rec, *alts])
    )
    else "open_frame"
  )
  promote = str(raw_dec.get("promote_to", "none"))
  return {
    "_raw_depends_on": raw_dec.get("depends_on"),
    "disposition": "needs_decision",
    "resolution_mode": resolution_mode,
    "severity": str(raw_dec.get("severity", "medium")),
    "file": file_key,
    "related_files": related,
    "line_start": line_start,
    "line_end": line_end,
    "symbol": symbol,
    "title": title,
    "question": question,
    "reachability": str(raw_dec.get("invariant_or_reachability", "")).strip(),
    "why": str(raw_dec.get("why", "")).strip(),
    "specimen": str(raw_dec.get("specimen", "")).strip(),
    "option_tradeoffs": option_tradeoffs,
    "recommendation_sacrifice": sacrifice,
    "recommendation": rec,
    "alternatives": alts,
    "promote_to": promote if promote in PROMOTE_TARGETS else "none",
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
    body = _strip_leading_recommended_tag(" ".join(str(item.get("label", "")).split()))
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
  parsed_opts: Sequence[_ParsedOption],
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
) -> tuple[list[str], bool]:
  primary = [opt.body for opt in parsed_opts[1:]]
  if primary:
    return primary, False

  seen_folded: set[str] = {parsed_opts[0].folded}
  fallback: list[str] = []
  for sid in valid_sources:
    source_alts = candidates[sid].get("alternatives")
    if not isinstance(source_alts, Sequence) or isinstance(source_alts, (str, bytes)):
      continue
    for item in cast("Sequence[object]", source_alts):
      body = _strip_leading_recommended_tag(" ".join(str(item).split()))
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


def _strip_leading_recommended_tag(text: str) -> str:
  current = text.strip()
  while current:
    lower = current.lower()
    if lower.startswith(RECOMMENDED_TAG_LOWER):
      close_idx = current.find(")")
      open_idx = current.find("(", 1)
      if close_idx > 0 and (open_idx < 0 or close_idx < open_idx):
        current = current[close_idx + 1 :].lstrip(" :-\u2014")
        continue
    if lower.startswith("recommended:"):
      current = current[len("recommended:") :].strip()
      continue
    break
  return current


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


def _is_single_axis_modal_ready(question: str, options: Sequence[str]) -> bool:
  trimmed = question.strip()
  if (
    "\n" in question
    or "\r" in question
    or len(trimmed) < MIN_QUESTION_CHARS
    or len(trimmed) > MAX_QUESTION_CHARS
  ):
    return False
  q_no_code = _strip_backtick_spans(trimmed)
  if (
    _count_interrogatives(q_no_code) > MAX_QUESTION_INTERROGATIVES
    or _has_paired_markers(q_no_code)
    or ";" in _strip_code_and_groups(trimmed)
  ):
    return False
  return _are_options_single_axis_ready(options)


def _are_options_single_axis_ready(options: Sequence[str]) -> bool:
  if len(options) < MIN_DECISION_OPTIONS or len(options) > MAX_DECISION_OPTIONS:
    return False
  bodies: list[str] = []
  folded_bodies: list[str] = []
  for idx, opt in enumerate(options):
    body = _validated_single_axis_option_body(opt, idx=idx)
    folded = " ".join(body.lower().split()) if body is not None else ""
    if body is None or folded in folded_bodies:
      return False
    bodies.append(body)
    folded_bodies.append(folded)

  if len(folded_bodies) == MIN_DECISION_OPTIONS and set(folded_bodies) <= TRIVIAL_BINARY_ANSWERS:
    return False
  top_opts = [_strip_code_and_groups(body) for body in bodies]
  return not _has_cartesian_matrix(top_opts)


def _validated_single_axis_option_body(opt: str, *, idx: int) -> str | None:
  has_bad_prefix = (
    not opt.startswith(RECOMMENDED_CANONICAL)
    if idx == 0
    else opt.lstrip().lower().startswith(RECOMMENDED_TAG_LOWER)
  )
  if (
    has_bad_prefix
    or "\n" in opt
    or "\r" in opt
    or len(opt) < MIN_OPTION_CHARS
    or len(opt) > MAX_OPTION_CHARS
  ):
    return None
  body = opt.removeprefix(RECOMMENDED_CANONICAL).strip() if idx == 0 else opt.strip()
  folded = " ".join(body.lower().split())
  if len(body) < MIN_OPTION_CHARS or folded == "other" or folded.startswith(("other:", "other (")):
    return None
  no_code = _strip_backtick_spans(body)
  if (
    _count_interrogatives(no_code) > 0
    or _has_paired_markers(no_code)
    or ";" in _strip_code_and_groups(body)
  ):
    return None
  return body


def _has_paired_markers(prose_without_code: str) -> bool:
  lowered = prose_without_code.lower()
  return any(
    _contains_marker(lowered, left) and _contains_marker(lowered, right)
    for left, right in PAIRED_BUNDLING_MARKERS
  )


def _contains_marker(lowered: str, marker: str) -> bool:
  is_word_marker = marker[0].isalnum() and marker[-1].isalnum()
  start = 0
  while (pos := lowered.find(marker, start)) >= 0:
    end = pos + len(marker)
    if is_word_marker:
      before_ok = pos == 0 or not lowered[pos - 1].isalnum()
      after_ok = end == len(lowered) or not lowered[end].isalnum()
    else:
      prev_ch = lowered[pos - 1] if pos > 0 else ""
      before_ok = pos == 0 or prev_ch.isspace() or prev_ch in MARKER_BOUNDARY_PUNCTUATION
      after_ok = (
        end == len(lowered) or lowered[end].isspace() or lowered[end] in MARKER_BOUNDARY_PUNCTUATION
      )
    if before_ok and after_ok:
      return True
    start = pos + 1
  return False


def _has_cartesian_matrix(top_opts: Sequence[str]) -> bool:
  if len(top_opts) < MIN_CARTESIAN_OPTIONS:
    return False
  for delim in CARTESIAN_DELIMITERS:
    if not all(delim in opt for opt in top_opts):
      continue
    parts = [opt.split(delim, 1) for opt in top_opts]
    heads = {part[0].strip().lower() for part in parts if part[0].strip()}
    tails = {part[1].strip().lower() for part in parts if part[1].strip()}
    if MIN_CARTESIAN_AXES <= len(heads) < len(top_opts) and MIN_CARTESIAN_AXES <= len(tails) < len(
      top_opts
    ):
      return True
  return False


def _strip_code_and_groups(text: str) -> str:
  out: list[str] = []
  idx = 0
  length = len(text)
  group_depth = 0
  while idx < length:
    ch = text[idx]
    if ch == "`":
      idx = _advance_past_backtick_span(text, idx, out)
      continue
    if ch in {"(", "["}:
      group_depth += 1
      out.append(" ")
    elif ch in {")", "]"} and group_depth > 0:
      group_depth -= 1
      out.append(" ")
    else:
      out.append(" " if group_depth > 0 else ch)
    idx += 1
  return " ".join("".join(out).split())


def _strip_backtick_spans(text: str) -> str:
  out: list[str] = []
  idx = 0
  length = len(text)
  while idx < length:
    if text[idx] != "`":
      out.append(text[idx])
      idx += 1
    else:
      idx = _advance_past_backtick_span(text, idx, out)
  return "".join(out)


def _advance_past_backtick_span(text: str, idx: int, out: list[str]) -> int:
  length = len(text)
  tick_end = idx
  while tick_end < length and text[tick_end] == "`":
    tick_end += 1
  fence = text[idx:tick_end]
  close_idx = text.find(fence, tick_end)
  if close_idx < 0:
    out.append(fence)
    return tick_end
  out.append(" ")
  return close_idx + len(fence)


def _count_interrogatives(prose: str) -> int:
  count = 0
  length = len(prose)
  for idx, ch in enumerate(prose):
    if ch != "?":
      continue
    prev_ch = prose[idx - 1] if idx > 0 else ""
    next_ch = prose[idx + 1] if idx + 1 < length else ""
    if prev_ch != "?" and (not next_ch or next_ch.isspace() or next_ch in {")", "]", '"', "'"}):
      count += 1
  return count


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
