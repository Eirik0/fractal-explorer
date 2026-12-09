"""Checklist-free Stage-1 Macro Critic and conditional Stage-2 Chief-Architect Arbiter."""

import dataclasses
import json
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import cast

from review_loop.deduplicate import SEVERITY_RANK, normalize_repo_path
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

STRUCTURAL_TRIGGER_PATTERNS: tuple[str, ...] = (
  "**/Cargo.toml",
  "**/package.json",
  "**/tsconfig*.json",
  "**/vite.config.ts",
  "**/pyrightconfig.json",
  "Makefile",
  "deny.toml",
  ".cargo/**",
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
  "requirements-dev.txt",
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

MACRO_SCHEMA: dict[str, object] = {
  "type": "object",
  "properties": {
    "challenges": {
      "type": "array",
      "maxItems": MAX_MACRO_CHALLENGES,
      "items": {
        "type": "object",
        "properties": {
          "severity": {"type": "string", "enum": ["high", "medium", "low"]},
          "scope": {"type": "array", "items": {"type": "string"}, "minItems": 1},
          "title": {"type": "string"},
          "invariant_or_phase_collision": {"type": "string"},
          "recommendation": {"type": "string"},
          "alternatives": {"type": "array", "items": {"type": "string"}},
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
    "vetoed_ids": {"type": "array", "items": {"type": "string"}},
    "decisions": {
      "type": "array",
      "maxItems": MAX_ARBITER_DECISIONS,
      "items": {
        "type": "object",
        "properties": {
          "source_ids": {"type": "array", "items": {"type": "string"}, "minItems": 1},
          "severity": {"type": "string", "enum": ["high", "medium", "low"]},
          "file": {"type": "string"},
          "related_files": {"type": "array", "items": {"type": "string"}},
          "symbol": {"type": "string"},
          "title": {"type": "string"},
          "invariant_or_reachability": {"type": "string"},
          "why": {"type": "string"},
          "recommendation": {"type": "string"},
          "alternatives": {"type": "array", "items": {"type": "string"}},
          "promote_to": {"type": "string", "enum": list(PROMOTE_TARGETS)},
        },
        "required": [
          "source_ids",
          "severity",
          "file",
          "title",
          "invariant_or_reachability",
          "why",
          "recommendation",
          "alternatives",
          "promote_to",
        ],
      },
    },
    "architectural_notes": {"type": "array", "items": {"type": "string"}},
  },
  "required": ["vetoed_ids", "decisions", "architectural_notes"],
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
  """Filtered tactical auto_fix list, <= 3 consolidated needs_decision items, and enriched review_map."""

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
  """Resolve 'holistic' vs 'step' review scope without conflating single-commit HEAD reviews with step checks."""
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
    fd.label.endswith(("(added)", "(deleted)", "(untracked)")) or "(renamed from " in fd.label or "(copied from " in fd.label
    for fd in digest.file_deltas
    if fd.role in {"prod", "test"}
  )
  touches_structural_path = any(
    any(PurePosixPath(fd.path).full_match(pat) for pat in STRUCTURAL_TRIGGER_PATTERNS) for fd in digest.file_deltas
  )
  return (
    len(bundle.commit_subjects) >= MIN_MULTI_COMMITS
    or bool(digest.pub_signature_deltas)
    or source_count >= MIN_STRUCTURAL_SOURCE_FILES
    or has_topology_mutation
    or touches_structural_path
  )


def build_macro_prompt(
  digest: StructuralDigest,
  *,
  user_goal: str,
  approved_decisions: str,
) -> str:
  """Build the checklist-free, zero-raw-diff Stage-1 Macro Critic prompt."""
  goal_block = f"\n## User Goal (Product / UX Outcome Only)\n{user_goal}\n" if user_goal else ""
  decisions_block = (
    f"\n## User-Approved Architectural Decisions (Monotonic Ledger - Do Not Revisit)\n{approved_decisions}\n"
    if approved_decisions
    else ""
  )
  return (
    f"You are the fresh-context **{MACRO_ROLE_TITLE}** reviewer for `fractal-explorer`.\n"
    "Operate as a root-cause, zero-base architectural and trajectory critic - NOT a line-by-line style/checklist linter "
    "(tactical lenses already check line-level bugs, formatting, and idioms).\n"
    "Follow `AGENTS.md` (already loaded in your system rules; never call `read_file` on `AGENTS.md` or `checklist.md`). "
    "Never call `run_command` (shell execution is disabled). Keep `read_file` calls <= 6 on high-signal structural seams.\n\n"
    "## Precedence Order & Subtractive Scope Bounds\n"
    "`S3 Explicit User Decisions > S0 Compiler/Tests > Hot-Path Mechanical Sympathy & Register Residency "
    "(AGENTS.md §1 & Law 2: Control vs. Hot Data Plane) > Single-Authority Minimalism (Law 3), Functional Core (Law 1), & "
    "ROADMAP Phase N+1..10 Fitness > Local DRY / SLAP / Textbook OOP`.\n"
    "- Never propose additive unprompted product features or speculative pre-1.0 backward-compatibility contortions.\n"
    '- Return `{"challenges": []}` when the branch skeleton is clean; emit at most `4` high-leverage challenges.\n'
    f"{goal_block}"
    f"{decisions_block}\n"
    "## Five Counterfactual Evaluation Axes\n"
    "1. **Domain Authority, Directionality, & Signature Ergonomics:** Verify single state ownership (`Law 3`, e.g. "
    "`SafeImage` owns pixel dimensions, never `CartesianSpace`), avoid contagious `&mut self` / `<'a>` ripple where `!Sync` "
    "`Cell<T>` or value types suffice, and preserve flat register-resident inner loops (`AGENTS.md §1 & Law 2`).\n"
    "2. **`ROADMAP.md` `Phase N+1` Trajectory & Zero-Prod-Caller Pruning:** Flag runtime-agnostic orchestration stranded in a "
    "host crate needed by `Phase N+1`, or `Phase N+2+` scaffolding / exports whose only callers are unit tests.\n"
    "3. **Representation Minimalism & Deletion Test:** Challenge custom scripts, hooks, string-built templates, stateless "
    "wrapper classes, or 10+ per-site lint attributes where a declarative template, root config, macro, or native tool "
    "works.\n"
    "4. **Bilateral Contract Symmetry, Policy Blast Radius, & Aggregate CI Matrix:** Check `UI == Server` constant limits, "
    "config-scoped linter exemptions, and cross-workflow `.github/workflows/*.yaml` build duplication.\n"
    "5. **Multi-Crate Ergonomics, Anti-Metric-Gaming, & Commit-Seam Atomicity:** Flag flat `pub use` export soup, artificial "
    "directory sharding or multi-concern test monoliths (`>500` LoC), and commits mixing bulk moves with feature edits.\n\n"
    f"{digest.markdown}\n\n"
    'Return your structured result via `finish` matching the schema (`{"challenges": []}` if structurally clean).'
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
  decisions_block = f"\n## Approved Decisions (Do Not Re-Litigate)\n{approved_decisions}\n" if approved_decisions else ""
  candidates_json = json.dumps(list(candidates.values()), indent=2)
  return (
    f"You are the **{ARBITER_ROLE_TITLE}** for `fractal-explorer`.\n"
    "Never call `run_command`. Keep `read_file` calls <= 2 (only to break a direct cross-tier conflict). "
    "You MUST ground every decision strictly in `source_ids` from Stage-1 Candidates below - never invent new IDs.\n\n"
    "## Arbitration Precedence & 4-Gate Monotonic Materiality Floor\n"
    "`S3 Approved Decisions > S0 Compiler/Tests > Hot-Path Register Residency (AGENTS.md §1 & Law 2) > "
    "Single-Authority Minimalism (Law 3), Functional Core (Law 1), & Phase N+1 Trajectory > Tactical Local DRY/SLAP`.\n"
    "1. **Veto Cross-Tier Regressions (`vetoed_ids`):** Veto any `A*` tactical `auto_fix` that leaks lower-stratum authority "
    "upward (e.g. adding `CartesianSpace::image_size()`), splits register-resident hot loops, adds lifetime sprawl, defends "
    "zero-production-caller exports, lacks end-to-end reachability, or polishes a file slated for macro deletion/move.\n"
    "2. **Enforce 4-Gate Materiality Floor & Cap `decisions <= 3`:** Keep a `D*`/`M*` decision ONLY if it delivers (A) net "
    "concept/code/attribute deletion, (B) domain-authority or hot-path preservation, (C) `Phase N+1` unblocking or bilateral "
    "contract/CI/security parity, or (D) commit-seam separation. Veto horizontal renames, pre-1.0 compatibility ceremony, and "
    "any item re-litigating Approved Decisions. Cluster multi-file symptoms of one root cause (`<= 3` decisions total), "
    "prefixing `recommendation` with `(Recommended) ` and tagging `promote_to`.\n"
    "3. **Synthesize `architectural_notes`:** Provide 1-3 concise bullets summarizing accepted design trade-offs or explicit "
    "`ROADMAP.md` deferrals for the human PR diff walkthrough.\n"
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
  """Deterministically project Arbiter output over valid Stage-1 candidate IDs and enrich review_map."""
  candidates = index_stage1_candidates(stage1)
  raw_vetoed = arbiter_result.get("vetoed_ids")
  vetoed_set: set[str] = (
    {str(v).strip() for v in cast("Sequence[object]", raw_vetoed) if str(v).strip() in candidates}
    if isinstance(raw_vetoed, Sequence) and not isinstance(raw_vetoed, str)
    else set()
  )

  decision_entries: list[tuple[list[str], dict[str, object]]] = []
  raw_decisions = arbiter_result.get("decisions")
  if isinstance(raw_decisions, Sequence) and not isinstance(raw_decisions, str):
    for item in cast("Sequence[object]", raw_decisions):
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
      decision_entries.append((valid_sources, _normalize_decision(dec_map, valid_sources, candidates, repo_root)))

  decision_entries.sort(key=lambda pair: _decision_sort_key(pair[1]))
  kept_entries = decision_entries[:MAX_ARBITER_DECISIONS]
  absorbed_ids: set[str] = {sid for sources, _ in kept_entries for sid in sources}
  capped_decisions = [dec for _, dec in kept_entries]

  surviving_auto = [
    dict(item) for idx, item in enumerate(stage1.auto_fix, 1) if f"A{idx}" not in vetoed_set and f"A{idx}" not in absorbed_ids
  ]

  raw_notes = arbiter_result.get("architectural_notes")
  notes = (
    [str(n).strip() for n in cast("Sequence[object]", raw_notes) if str(n).strip()]
    if isinstance(raw_notes, Sequence) and not isinstance(raw_notes, str)
    else []
  )
  enriched_map = {**base_review_map, "architectural_notes": notes}
  return ArbitrationOutcome(
    auto_fix=surviving_auto,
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
) -> dict[str, object]:
  rec = str(raw_dec.get("recommendation", "")).strip()
  if rec and not rec.startswith("(Recommended)"):
    rec = f"(Recommended) {rec}"
  file_key = normalize_repo_path(str(raw_dec.get("file", "")), repo_root)
  raw_related = raw_dec.get("related_files")
  related = (
    [normalize_repo_path(str(p), repo_root) for p in cast("Sequence[object]", raw_related) if str(p).strip()]
    if isinstance(raw_related, Sequence) and not isinstance(raw_related, str)
    else []
  )
  raw_alts = raw_dec.get("alternatives")
  alts = (
    [str(a).strip() for a in cast("Sequence[object]", raw_alts) if str(a).strip()]
    if isinstance(raw_alts, Sequence) and not isinstance(raw_alts, str)
    else []
  )
  reviewers: list[str] = [ARBITER_ROLE_TITLE]
  for sid in valid_sources:
    src_revs = candidates[sid].get("reviewers")
    if isinstance(src_revs, Sequence) and not isinstance(src_revs, str):
      for rev in cast("Sequence[object]", src_revs):
        if str(rev) not in reviewers:
          reviewers.append(str(rev))
    elif sid.startswith("M") and MACRO_ROLE_TITLE not in reviewers:
      reviewers.append(MACRO_ROLE_TITLE)

  line_start, line_end, inherited_symbol = _inherit_tactical_location(file_key, valid_sources, candidates, repo_root)
  symbol = str(raw_dec.get("symbol", "")).strip() or inherited_symbol
  promote = str(raw_dec.get("promote_to", "none"))
  return {
    "disposition": "needs_decision",
    "severity": str(raw_dec.get("severity", "medium")),
    "file": file_key,
    "related_files": list(dict.fromkeys(p for p in related if p and p != file_key)),
    "line_start": line_start,
    "line_end": line_end,
    "symbol": symbol,
    "title": str(raw_dec.get("title", "")).strip(),
    "reachability": str(raw_dec.get("invariant_or_reachability", "")).strip(),
    "why": str(raw_dec.get("why", "")).strip(),
    "recommendation": rec,
    "alternatives": alts,
    "promote_to": promote if promote in PROMOTE_TARGETS else "none",
    "reviewers": reviewers,
  }


def _inherit_tactical_location(
  file_key: str,
  valid_sources: Sequence[str],
  candidates: Mapping[str, Mapping[str, object]],
  repo_root: Path,
) -> tuple[int, int, str]:
  tactical = [candidates[sid] for sid in valid_sources if sid.startswith(("A", "D"))]
  chosen = next((c for c in tactical if normalize_repo_path(str(c.get("file", "")), repo_root) == file_key), None)
  if chosen is None:
    return 1, 1, ""
  start = max(1, int(cast("int", chosen.get("line_start", 1))))
  end = max(start, int(cast("int", chosen.get("line_end", start))))
  return start, end, str(chosen.get("symbol", "")).strip()


def _decision_sort_key(entry: Mapping[str, object]) -> tuple[int, str, str]:
  return (
    SEVERITY_RANK.get(str(entry.get("severity", "low")), 3),
    str(entry.get("file", "")),
    str(entry.get("title", "")),
  )
