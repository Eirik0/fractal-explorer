"""Checklist-free Stage-1 Macro Critic scope resolution, trigger predicates, and prompt builder."""

from collections.abc import Sequence
from pathlib import Path, PurePosixPath

from review_loop.decoders import load_project_review_config
from review_loop.digest import StructuralDigest
from review_loop.git_diff import DEFAULT_REPO_ROOT, DiffBundle


MACRO_LENS_ID = "macro-architecture-trajectory"
MACRO_ROLE_TITLE = "Macro Critic [macro-architecture-trajectory]: Ontology, Trajectory, & Seams"

VALID_SCOPES = frozenset({"holistic", "step"})
FAST_STEP_MODELS = frozenset({"flash", "flash_lite"})

MIN_MULTI_COMMITS = 2
MIN_STRUCTURAL_SOURCE_FILES = 4
_MAX_MACRO_CHALLENGES = 4

_STRUCTURAL_TRIGGER_PATTERNS: tuple[str, ...] = (
  "**/Cargo.toml",
  "**/package.json",
  "**/tsconfig*.json",
  "**/vite.config.ts",
  "justfile",
  "knip.json",
  "mise.toml",
  "project.toml",
  "pyproject.toml",
  "repo_lint.toml",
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
  "tools/tasks/**",
  "**/*api.ts",
  "**/api.ts",
)

_STR_FIELD: dict[str, object] = {"type": "string"}
_STR_LIST_FIELD: dict[str, object] = {"type": "array", "items": _STR_FIELD}
_SEVERITY_FIELD: dict[str, object] = {"type": "string", "enum": ["high", "medium", "low"]}

MACRO_SCHEMA: dict[str, object] = {
  "type": "object",
  "properties": {
    "challenges": {
      "type": "array",
      "maxItems": _MAX_MACRO_CHALLENGES,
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
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> bool:
  """Determine whether Stage 1 should co-schedule the checklist-free Macro Critic in parallel."""
  if scope != "holistic":
    return False
  if prior_fixes:
    return digest.pass2_macro_trigger
  source_count = sum(1 for fd in digest.file_deltas if fd.role in {"prod", "test"})
  has_topology_mutation = any(
    fd.label.endswith(("(added)", "(deleted)", "(untracked)"))
    or "(renamed from " in fd.label
    or "(copied from " in fd.label
    for fd in digest.file_deltas
    if fd.role in {"prod", "test"}
  )
  trigger_patterns = (
    *_STRUCTURAL_TRIGGER_PATTERNS,
    *load_project_review_config(repo_root).structural_triggers,
  )
  touches_structural_path = any(
    any(PurePosixPath(fd.path).full_match(pat) for pat in trigger_patterns)
    for fd in digest.file_deltas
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
  prior_fixes: str = "",
  round2_focus_files: Sequence[str] = (),
) -> str:
  """Build the checklist-free, zero-raw-diff Stage-1 Macro Critic prompt."""
  goal_block = f"\n## User Goal (Product / UX Outcome Only)\n{user_goal}\n" if user_goal else ""
  decisions_block = (
    "\n## User-Approved Architectural Decisions (Monotonic Ledger - Do Not Revisit)\n"
    f"{approved_decisions}\n"
    if approved_decisions
    else ""
  )
  round2_block = format_round2_convergence_block(
    prior_fixes, digest.pass2_delta_markdown, round2_focus_files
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
    f"{decisions_block}"
    f"{round2_block}\n"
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


def format_round2_convergence_block(
  prior_fixes: str,
  pass2_delta_markdown: str,
  round2_focus_files: Sequence[str] = (),
) -> str:
  """Format Round-2 convergence context, expanded 1-hop focus paths, and Pass-2 delta markdown."""
  cleaned_fixes = prior_fixes.strip()
  cleaned_delta = pass2_delta_markdown.strip()
  cleaned_focus = [path.strip() for path in round2_focus_files if path.strip()]
  if not cleaned_fixes and not cleaned_delta and not cleaned_focus:
    return ""
  parts = ["\n## Round 2 Convergence Context (`prior_fixes`)"]
  if cleaned_fixes:
    parts.append(
      "Evaluate strictly in Round 2 convergence mode: reject nitpick churn or flip-flopping "
      "outside Round 1's fix surface while still flagging real reachable defects, Law 2 bloat, "
      "or structural regressions introduced by the Round 1 fixes:\n\n"
      f"{cleaned_fixes}"
    )
  if cleaned_focus:
    focus_items = "\n".join(f"- `{path}`" for path in cleaned_focus)
    parts.append(f"### Expanded Round 2 Focus & 1-Hop Dependents\n{focus_items}")
  if cleaned_delta:
    parts.append(cleaned_delta)
  return "\n\n".join(parts) + "\n"
