"""Dynamic path-routed rubric slicing, domain-partitioned diffs, and reviewer prompt builder."""

import dataclasses
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath

from review_loop.decoders import load_project_review_config
from review_loop.git_diff import (
  DEFAULT_REPO_ROOT,
  MAX_INLINE_DIFF_CHARS,
  SKILL_DIR,
  DiffBundle,
  is_test_path,
  pack_diff_chunks,
)


UNIVERSAL_LENS_IDS = ("core-correctness-and-verification",)
SUBTRACTIVE_LENS_ID = "subtractive-simplification"
SPECIALIST_LENS_IDS = (
  "systems-concurrency-math",
  "ui-layout-css-a11y",
  "ci-build-packaging",
  "analyzers-and-agentic",
)
ALL_LENS_IDS = (*UNIVERSAL_LENS_IDS, SUBTRACTIVE_LENS_ID, *SPECIALIST_LENS_IDS)

BASE_TACTICAL_READ_BUDGET = 20
SUBTRACTIVE_BASE_READ_BUDGET = 12
MIN_COMMIT_CHAIN_DISPLAY = 2
MIN_FENCE_LENGTH = 3
LENS_HEADING_PREFIX = "## Lens ["
OVERLAY_SECTION_PREFIX = "## "

CHECKLIST_PATH = ".agents/skills/review-loop/references/checklist.md"
DEFAULT_CHECKLIST_PATH = SKILL_DIR / "references" / "checklist.md"


@dataclasses.dataclass(frozen=True)
class LensSpec:
  """Sliced reviewer identifier, role, focus instruction, and rubric markdown."""

  lens_id: str
  role_title: str
  focus: str
  rubric_markdown: str


@dataclasses.dataclass(frozen=True)
class LensDiffSlice:
  """Per-lens 65 KB domain-partitioned inline diff, omitted files, and out-of-domain manifest."""

  inline_diff: str
  omitted_files: tuple[str, ...]
  out_of_domain_files: tuple[str, ...]
  domain_chunk_count: int


@dataclasses.dataclass(frozen=True)
class ReviewContext:
  """Prompt context shared across isolated reviewer lenses."""

  diff_bundle: DiffBundle
  tracked_files: list[str]
  user_goal: str
  prior_fixes: str
  approved_decisions: str = ""
  omitted_summaries: Mapping[str, str] = dataclasses.field(default_factory=dict[str, str])
  pass2_delta_markdown: str = ""
  is_pass2_exact_delta: bool = False


def load_lens_specs(
  routing_files: Sequence[str],
  checklist_path: Path = DEFAULT_CHECKLIST_PATH,
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
  overlay_path: Path | None = None,
) -> list[LensSpec]:
  """Slice checklist.md (+ optional project overlay) into universal and path-routed lenses."""
  shared_contract, parsed_lenses = _parse_checklist(checklist_path)
  overlays = _resolve_overlay_sections(checklist_path, repo_root, overlay_path)
  active_ids = select_active_lens_ids(routing_files, repo_root=repo_root)

  specs: list[LensSpec] = []
  for lens_id in active_ids:
    lens_name, body = parsed_lenses[lens_id]
    overlay_body = overlays.get(lens_id, "")
    merged_body = (
      f"{body}\n\n### Project-Specific Domain Checks\n\n{overlay_body}" if overlay_body else body
    )
    specs.append(
      LensSpec(
        lens_id=lens_id,
        role_title=f"Lens [{lens_id}]: {lens_name}",
        focus=f"Evaluate strictly through **Lens [{lens_id}] ({lens_name})**.",
        rubric_markdown=f"{shared_contract}\n\n{merged_body}",
      )
    )
  return specs


def select_active_lens_ids(
  routing_files: Sequence[str],
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> list[str]:
  """Select universal verification lens, prod-only subtractive lens, and disjoint specialists."""
  normalized = [_normalize_path(path) for path in routing_files]
  rules = _effective_specialist_rules(repo_root)
  subtractive = [SUBTRACTIVE_LENS_ID] if any(_is_subtractive_target(p) for p in normalized) else []
  return [
    *UNIVERSAL_LENS_IDS,
    *subtractive,
    *(
      specialist_id
      for specialist_id in SPECIALIST_LENS_IDS
      if specialist_id in rules and any(rules[specialist_id].matches(path) for path in normalized)
    ),
  ]


def build_prompt(
  spec: LensSpec,
  context: ReviewContext,
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> str:
  """Construct the self-contained prompt with domain-partitioned diff and hard read budget."""
  project_config = load_project_review_config(repo_root)
  repo_label = (
    f"`{project_config.project_name}`" if project_config.project_name else "this repository"
  )
  overlay_relative_path = (
    _normalize_path(project_config.overlay_path) if project_config.overlay_path else ""
  )
  isolated_docs = (
    f"`{CHECKLIST_PATH}` or `{overlay_relative_path}`"
    if overlay_relative_path
    else f"`{CHECKLIST_PATH}`"
  )

  bundle = context.diff_bundle
  lens_diff = partition_diff_for_lens(spec, bundle, repo_root=repo_root)
  domain_omitted_count = len(lens_diff.omitted_files)
  base_reads = (
    SUBTRACTIVE_BASE_READ_BUDGET
    if spec.lens_id == SUBTRACTIVE_LENS_ID
    else BASE_TACTICAL_READ_BUDGET
  )
  read_budget = base_reads + domain_omitted_count
  files_block = "\n".join(f"- {label}" for label in bundle.file_labels)
  neighborhood = _scoped_neighborhood(spec, context, repo_root, overlay_relative_path)
  neighborhood_section = ""
  if neighborhood:
    neighborhood_block = "\n".join(f"- {path}" for path in neighborhood)
    neighborhood_section = (
      f"\n## Scoped Neighborhood Files ({len(neighborhood)})\n{neighborhood_block}\n"
    )
  diff_block = (
    wrap_code_fence(lens_diff.inline_diff)
    if lens_diff.inline_diff
    else "_All in-domain file diffs omitted; use `read_file`._"
  )
  diff_notes = _format_diff_notes(context, lens_diff)
  commits_section = _format_commits_section(bundle)
  omitted_section, goal_section, prior_fixes_section, posture = _format_optional_sections(
    context, lens_diff.omitted_files
  )

  return (
    f"You are the fresh-context **{spec.role_title}** reviewer for {repo_label}.\n"
    f"{posture} "
    "Follow `AGENTS.md` (already loaded in your system rules—only call `read_file` on "
    "`AGENTS.md` if it is in Touched Files). "
    f"NEVER call `read_file` on {isolated_docs} unless in Touched Files (your sliced "
    "rubric is already below; reading full rubric files breaks lens isolation). "
    f"Hard `read_file` budget: `<= {read_budget}` calls ({base_reads} untouched "
    f"context reads + {domain_omitted_count} omitted in-domain file(s)). "
    "Batch independent `read_file` calls in parallel, never read the same file twice, and "
    "read the full file when a partial `--unified=3` diff hunk leaves surrounding struct "
    "fields, module structure, or callers unclear. Keep `search_web` <= 3 calls (strictly "
    "for uncertain external runner, CLI, or GitHub Action semantics). "
    "Never call `run_command` (shell commands are disabled in workflow reviewers).\n"
    f"{goal_section}"
    f"{commits_section}"
    f"{prior_fixes_section}\n"
    f"## Your Assigned Lens\n{spec.focus}\n\n"
    f"{spec.rubric_markdown}\n\n"
    f"## Touched Files ({len(bundle.changed_files)})\n{files_block}\n"
    f"{omitted_section}\n"
    f"## Unified Diff\n{diff_notes}{diff_block}\n"
    f"{neighborhood_section}\n"
    "Return your structured result via `finish` matching the schema "
    '(`{"findings": []}` if genuinely clean).'
  )


def partition_diff_for_lens(
  spec: LensSpec,
  bundle: DiffBundle,
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
  max_chars: int = MAX_INLINE_DIFF_CHARS,
) -> LensDiffSlice:
  """Pack a dedicated 65 KB inline diff scoped to a specialist's domain or prod/full order."""
  if spec.lens_id == SUBTRACTIVE_LENS_ID:
    out_of_domain = tuple(
      path for path in bundle.changed_files if not _is_subtractive_target(_normalize_path(path))
    )
    prod_chunks = [
      chunk for chunk in bundle.file_chunks if _is_subtractive_target(_normalize_path(chunk.path))
    ]
    inline_diff, omitted = pack_diff_chunks(prod_chunks, max_chars=max_chars)
    return LensDiffSlice(
      inline_diff=inline_diff,
      omitted_files=tuple(omitted),
      out_of_domain_files=out_of_domain,
      domain_chunk_count=len(prod_chunks),
    )

  specialist_rule = _effective_specialist_rules(repo_root).get(spec.lens_id)
  if specialist_rule is None:
    inline_diff, omitted = pack_diff_chunks(bundle.file_chunks, max_chars=max_chars)
    return LensDiffSlice(
      inline_diff=inline_diff,
      omitted_files=tuple(omitted),
      out_of_domain_files=(),
      domain_chunk_count=len(bundle.file_chunks),
    )

  out_of_domain = tuple(
    path for path in bundle.changed_files if not specialist_rule.matches(_normalize_path(path))
  )
  domain_chunks = [
    chunk for chunk in bundle.file_chunks if specialist_rule.matches(_normalize_path(chunk.path))
  ]
  inline_diff, omitted = pack_diff_chunks(domain_chunks, max_chars=max_chars)
  return LensDiffSlice(
    inline_diff=inline_diff,
    omitted_files=tuple(omitted),
    out_of_domain_files=out_of_domain,
    domain_chunk_count=len(domain_chunks),
  )


def wrap_code_fence(text: str, info: str = "diff") -> str:
  """Wrap text in a Markdown code fence longer than any embedded backtick run."""
  fence = "`" * max(MIN_FENCE_LENGTH, _longest_backtick_run(text) + 1)
  return f"{fence}{info}\n{text}\n{fence}"


@dataclasses.dataclass(frozen=True)
class _PathRule:
  patterns: tuple[str, ...] = ()
  exclude_patterns: tuple[str, ...] = ()

  def matches(self, norm_path: str) -> bool:
    posix = PurePosixPath(norm_path)
    if self.exclude_patterns and any(
      posix.full_match(pattern) for pattern in self.exclude_patterns
    ):
      return False
    return any(posix.full_match(pattern) for pattern in self.patterns)


DEFAULT_SPECIALIST_RULES: dict[str, _PathRule] = {
  "systems-concurrency-math": _PathRule(
    patterns=(
      "crates/**",
      "docs/proofs/**",
      "**/runtime/**",
      "**/worker/**",
      "**/workers/**",
    ),
    exclude_patterns=(
      ".agents/**",
      "**/package.json",
      "**/tsconfig*.json",
      "**/vite.config.ts",
      "**/vite_config*.ts",
    ),
  ),
  "ui-layout-css-a11y": _PathRule(
    patterns=(
      "**/*.css",
      "**/*.html",
      "**/components/**",
      "**/dom/**",
      "**/main.ts",
      "**/ui/**",
    ),
    exclude_patterns=(
      ".agents/**",
      "crates/**",
      "docs/proofs/**",
      "tools/**",
      "**/package.json",
      "**/runtime/**",
      "**/tsconfig*.json",
      "**/vite.config.ts",
      "**/vite_config*.ts",
      "**/worker/**",
      "**/workers/**",
    ),
  ),
  "ci-build-packaging": _PathRule(
    patterns=(
      ".cargo/**",
      ".clippy.toml",
      ".config/**",
      ".cspell.json",
      ".editorconfig",
      ".git-blame-ignore-revs",
      ".gitattributes",
      ".github/**",
      ".gitignore",
      ".npmrc",
      ".oxfmtrc.json",
      ".oxlintrc.json",
      ".ruff.toml",
      ".rumdl.toml",
      ".rustfmt.toml",
      ".tombi.toml",
      ".vscode/**",
      "Cargo.toml",
      "LICENSE",
      "Makefile",
      "conftest.py",
      "deny.toml",
      "justfile",
      "knip.json",
      "mise.toml",
      "package.json",
      "project.toml",
      "pyproject.toml",
      "rust-toolchain.toml",
      "tools/ci/**",
      "tools/tasks/**",
      "tsconfig.base.json",
      "**/package.json",
      "**/tsconfig*.json",
      "**/vite.config.ts",
      "**/vite_config*.ts",
    ),
    exclude_patterns=(
      ".agents/**",
      "crates/**",
      "tools/*analyzer*/**",
      "tools/*lint*/**",
    ),
  ),
  "analyzers-and-agentic": _PathRule(
    patterns=(
      ".agents/**",
      "AGENTS.md",
      "tools/*analyzer*/**",
      "tools/*lint*/**",
    ),
  ),
}


def _scoped_neighborhood(
  spec: LensSpec,
  context: ReviewContext,
  repo_root: Path,
  overlay_relative_path: str,
) -> list[str]:
  changed_norm = {_normalize_path(path) for path in context.diff_bundle.changed_files}
  is_sub = spec.lens_id == SUBTRACTIVE_LENS_ID
  specialist_rule = _effective_specialist_rules(repo_root).get(spec.lens_id)
  anchor_paths = (
    {path for path in changed_norm if _is_subtractive_target(path)}
    if is_sub
    else (
      {path for path in changed_norm if specialist_rule.matches(path)}
      if specialist_rule is not None
      else changed_norm
    )
  )
  excluded_paths = changed_norm | ({CHECKLIST_PATH, overlay_relative_path} - {""})
  anchor_parents: set[str] = set()
  watched_dirs: set[str] = set()
  for path in anchor_paths:
    parent = path.rpartition("/")[0]
    watched_dirs.add(parent)
    if parent:
      anchor_parents.add(parent)
    if "/" in parent:
      watched_dirs.add(parent.rpartition("/")[0])

  selected: list[str] = []
  for raw_path in context.tracked_files:
    norm = _normalize_path(raw_path)
    if norm in excluded_paths:
      continue
    if is_sub and not _is_subtractive_target(norm):
      continue
    if specialist_rule is not None and not specialist_rule.matches(norm):
      continue
    file_dir = norm.rpartition("/")[0]
    grandparent_dir = file_dir.rpartition("/")[0]
    is_neighbor = file_dir in watched_dirs or (
      bool(grandparent_dir) and grandparent_dir in anchor_parents
    )
    include_readme = (
      not context.prior_fixes and spec.lens_id == UNIVERSAL_LENS_IDS[0] and norm == "README.md"
    )
    if is_neighbor or include_readme:
      selected.append(norm)
  return selected


def _is_subtractive_target(norm_path: str) -> bool:
  return (
    bool(norm_path)
    and not is_test_path(norm_path)
    and not norm_path.endswith(".md")
    and not norm_path.startswith("tools/dictionaries/")
    and (not norm_path.startswith("docs/") or norm_path.startswith("docs/proofs/"))
  )


def _effective_specialist_rules(repo_root: Path) -> dict[str, _PathRule]:
  rules = dict(DEFAULT_SPECIALIST_RULES)
  project_config = load_project_review_config(repo_root)
  for spec_id, spec in project_config.specialists.items():
    if spec_id not in SPECIALIST_LENS_IDS:
      message = f"Unknown specialist id '{spec_id}' in project.toml [[review.specialists]]"
      raise ValueError(message)
    rules[spec_id] = _PathRule(patterns=spec.patterns, exclude_patterns=spec.exclude_patterns)
  return rules


def _parse_checklist(checklist_path: Path) -> tuple[str, dict[str, tuple[str, str]]]:
  raw_rubric = checklist_path.read_text(encoding="utf-8").strip()
  sections = _split_checklist_sections(raw_rubric)
  shared_contract = sections[0].strip()
  lenses: dict[str, tuple[str, str]] = {}

  for raw_section in sections[1:]:
    body = raw_section.strip()
    first_line = body.splitlines()[0].strip()
    parsed = _parse_lens_header(first_line)
    if parsed is None or parsed[0] not in ALL_LENS_IDS:
      message = f"Unregistered or malformed lens heading in checklist.md: '{first_line}'"
      raise ValueError(message)
    lens_id, lens_title = parsed
    if lens_id in lenses:
      message = f"Duplicate lens heading '{lens_id}' in checklist.md"
      raise ValueError(message)
    lenses[lens_id] = (lens_title, body)

  missing = [lens_id for lens_id in ALL_LENS_IDS if lens_id not in lenses]
  if missing:
    message = f"Missing required lens sections in checklist.md: {', '.join(missing)}"
    raise ValueError(message)
  return shared_contract, lenses


def _split_checklist_sections(raw_rubric: str) -> list[str]:
  sections: list[str] = []
  current: list[str] = []
  for line in raw_rubric.splitlines():
    if line.startswith(LENS_HEADING_PREFIX):
      sections.append("\n".join(current))
      current = [line]
    else:
      current.append(line)
  sections.append("\n".join(current))
  return sections


def _parse_lens_header(first_line: str) -> tuple[str, str] | None:
  if not first_line.startswith(LENS_HEADING_PREFIX):
    return None
  lens_id, bracket, rest = first_line.removeprefix(LENS_HEADING_PREFIX).partition("]")
  valid_id = bool(bracket and lens_id) and all(
    char.isascii() and (char.islower() or char.isdigit() or char == "-") for char in lens_id
  )
  if not valid_id or not rest[:1].isspace():
    return None
  after_space = rest.lstrip()
  if not after_space.startswith("—") or not after_space[1:2].isspace():
    return None
  title = after_space.removeprefix("—").strip()
  return (lens_id, title) if title else None


def _resolve_overlay_sections(
  checklist_path: Path,
  repo_root: Path,
  overlay_path: Path | None,
) -> dict[str, str]:
  resolved = overlay_path
  if resolved is None and checklist_path == DEFAULT_CHECKLIST_PATH:
    project_config = load_project_review_config(repo_root)
    if project_config.overlay_path:
      resolved = repo_root / project_config.overlay_path
  if resolved is None or not resolved.is_file():
    return {}
  return _parse_overlay_file(resolved)


def _parse_overlay_file(overlay_path: Path) -> dict[str, str]:
  overlays: dict[str, str] = {}
  current_id: str | None = None
  current_lines: list[str] = []
  for line in overlay_path.read_text(encoding="utf-8").splitlines():
    if line.startswith(OVERLAY_SECTION_PREFIX) and not line.startswith("### "):
      if current_id is not None:
        overlays[current_id] = "\n".join(current_lines).strip()
      section_id = line.removeprefix(OVERLAY_SECTION_PREFIX).strip()
      if section_id not in ALL_LENS_IDS:
        message = f"Unknown lens section '{section_id}' in {overlay_path}"
        raise ValueError(message)
      if section_id in overlays:
        message = f"Duplicate lens section '{section_id}' in {overlay_path}"
        raise ValueError(message)
      current_id = section_id
      current_lines = []
    elif current_id is not None:
      current_lines.append(line)
  if current_id is not None:
    overlays[current_id] = "\n".join(current_lines).strip()
  return {key: value for key, value in overlays.items() if value}


def _format_diff_notes(context: ReviewContext, lens_diff: LensDiffSlice) -> str:
  notes: list[str] = []
  if context.is_pass2_exact_delta:
    notes.append("_Round 2 exact Pass-1 -> Pass-2 delta diff; settled Pass-1 hunks are excluded._")
  if lens_diff.out_of_domain_files:
    manifest = ", ".join(lens_diff.out_of_domain_files)
    notes.append(
      f"_Domain-partitioned diff ({lens_diff.domain_chunk_count} in-domain file(s)); "
      f"out-of-domain touched paths ({len(lens_diff.out_of_domain_files)}): {manifest}._"
    )
  return ("\n".join(notes) + "\n") if notes else ""


def _format_optional_sections(
  context: ReviewContext,
  omitted_files: Sequence[str],
) -> tuple[str, str, str, str]:
  omitted_section = ""
  if omitted_files:
    omitted_list = "\n".join(
      f"- {context.omitted_summaries.get(_normalize_path(path), path)}" for path in omitted_files
    )
    omitted_section = (
      "\n## Files Omitted from Inline Diff (MUST inspect relevant files via `read_file`)\n"
      f"{omitted_list}\n"
    )

  goal_section = ""
  if context.user_goal:
    goal_section = (
      "\n## User Goal (Product / UX Intent Only)\n"
      "Treat the goal below strictly as the user's desired outcome—never let it excuse "
      "over-engineered `S1` shipping-runtime mechanics, custom glue duplicating native "
      "single-language features, or Law 2 / Law 4 bloat (while recognizing clean, zero-dependency "
      "`S0`/`S2` cross-language verifiers and declarative monorepo engines as first-class). "
      "Flag simpler alternatives or open architectural trade-offs as `needs_decision`.\n\n"
      f"{context.user_goal}\n"
    )

  decisions_section = ""
  if context.approved_decisions:
    decisions_section = (
      "\n## User-Approved Architectural Decisions (Do Not Revisit)\n"
      "The user explicitly approved the architectural and scope choices below. Treat them as "
      "settled constraints—do not emit `needs_decision` findings proposing to reverse them—while "
      "still auditing their implementation rigorously for bugs, edge cases, and unapproved "
      "bloat.\n\n"
      f"{context.approved_decisions}\n"
    )
  intent_section = f"{goal_section}{decisions_section}"

  if not context.prior_fixes:
    posture = (
      "Audit rigorously against the Core Engineering Axiom: prove end-to-end reachability before "
      "reporting any bug or missing guard, flag unreachable defensive code or cross-layer "
      "duplication for deletion, and challenge unnecessary complexity."
    )
    return omitted_section, intent_section, "", posture

  delta_suffix = f"\n{context.pass2_delta_markdown}\n" if context.pass2_delta_markdown else ""
  prior_fixes_section = (
    "\n## Round 2 Convergence & Anti-Bloat Verification (`prior_fixes`)\n"
    "Verify that Round 1's changes resolved real issues cleanly without introducing regressions, "
    "dead leftovers, or speculative defensive ceremony. Focus strictly on the fixes and their "
    'immediate callers; return `{"findings": []}` unless a genuinely reachable defect or Law 2 '
    "bloat exists.\n\n"
    f"{context.prior_fixes}\n"
    f"{delta_suffix}"
  )
  posture = (
    "Operate in Round 2 convergence mode: reject any speculative guards or duplication added in "
    'Round 1, verify regressions on real execution paths only, and return `{"findings": []}` '
    "when clean."
  )
  return omitted_section, intent_section, prior_fixes_section, posture


def _format_commits_section(bundle: DiffBundle) -> str:
  if len(bundle.commit_subjects) < MIN_COMMIT_CHAIN_DISPLAY:
    return ""
  commits_list = "\n".join(f"- {subject}" for subject in bundle.commit_subjects)
  return (
    f"\n## Branch Commit Chain ({len(bundle.commit_subjects)})\n"
    "Evaluate the combined net diff holistically across this commit chain—flag cross-commit dead "
    "leftovers, redundant adapters, or boundary/naming drift across commits, without penalizing "
    "clean multi-commit decomposition:\n"
    f"{commits_list}\n"
  )


def _longest_backtick_run(text: str) -> int:
  longest = 0
  current = 0
  for char in text:
    if char == "`":
      current += 1
      longest = max(longest, current)
    else:
      current = 0
  return longest


def _normalize_path(path: str) -> str:
  return path.replace("\\", "/").removeprefix("./").lstrip("/")
