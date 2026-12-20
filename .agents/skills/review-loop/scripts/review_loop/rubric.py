"""Dynamic path-routed rubric slicing, project overlays, and reviewer prompt construction."""

import dataclasses
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath

from review_loop.decoders import load_project_review_config
from review_loop.git_diff import (
  DEFAULT_REPO_ROOT,
  SKILL_DIR,
  DiffBundle,
  PromptDiffSlice,
  slice_diff_bundle,
)


UNIVERSAL_LENS_IDS = ("simplification-architecture", "idioms-tests-docs")
SPECIALIST_LENS_IDS = (
  "systems-concurrency-math",
  "ui-layout-css-a11y",
  "ci-build-tooling",
  "linters-agentic-meta",
)
ALL_LENS_IDS = (*UNIVERSAL_LENS_IDS, *SPECIALIST_LENS_IDS)

MIN_COMMIT_CHAIN_DISPLAY = 2
MIN_FENCE_LENGTH = 3
LENS_HEADING_PREFIX = "## Lens ["
OVERLAY_SECTION_PREFIX = "## "

CHECKLIST_REL_PATH = ".agents/skills/review-loop/references/checklist.md"
DEFAULT_CHECKLIST_PATH = SKILL_DIR / "references" / "checklist.md"


@dataclasses.dataclass(frozen=True)
class LensSpec:
  """Sliced reviewer identifier, role, focus instruction, and rubric markdown."""

  lens_id: str
  role_title: str
  focus: str
  rubric_markdown: str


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
  round2_focus_files: tuple[str, ...] = ()
  prompt_diff: PromptDiffSlice | None = None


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
  """Select universal lenses plus path-matched domain specialists for routing_files."""
  normalized = [_normalize_path(path) for path in routing_files]
  rules = _effective_specialist_rules(repo_root)
  return [
    *UNIVERSAL_LENS_IDS,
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
  """Construct the self-contained prompt for a single fresh-context reviewer."""
  proj_cfg = load_project_review_config(repo_root)
  repo_label = f"`{proj_cfg.project_name}`" if proj_cfg.project_name else "this repository"
  overlay_rel = _normalize_path(proj_cfg.overlay_path) if proj_cfg.overlay_path else ""
  isolated_docs = (
    f"`{CHECKLIST_REL_PATH}` or `{overlay_rel}`" if overlay_rel else f"`{CHECKLIST_REL_PATH}`"
  )

  bundle = context.diff_bundle
  prompt_diff = (
    context.prompt_diff
    if context.prompt_diff is not None
    else slice_diff_bundle(bundle, context.round2_focus_files)
  )
  files_block = "\n".join(f"- {label}" for label in bundle.file_labels)
  neighborhood = _scoped_neighborhood(spec, context, repo_root, overlay_rel)
  neighborhood_section = ""
  if neighborhood:
    neighborhood_block = "\n".join(f"- {path}" for path in neighborhood)
    neighborhood_section = (
      f"\n## Scoped Neighborhood Files ({len(neighborhood)})\n{neighborhood_block}\n"
    )
  if prompt_diff.inline_diff:
    diff_block = wrap_code_fence(prompt_diff.inline_diff)
  elif prompt_diff.is_focus_sliced and not prompt_diff.omitted_files:
    diff_block = (
      "_No diff hunks in Round 2 focus files; inspect focused files via `read_file` if needed._"
    )
  else:
    diff_block = "_All file diffs omitted; use `read_file`._"
  diff_note = (
    f"_Round 2 focus slice: showing diffs only for `round2_focus_files` "
    f"({prompt_diff.focused_chunk_count} of {len(bundle.file_chunks)} changed diff files); "
    "settled branch files are excluded from inline diff and omitted-file lists._\n"
    if prompt_diff.is_focus_sliced
    else ""
  )
  commits_section = _format_commits_section(bundle)
  omitted_section, goal_section, prior_fixes_section, posture = _format_optional_sections(
    context, prompt_diff.omitted_files
  )

  return (
    f"You are the fresh-context **{spec.role_title}** reviewer for {repo_label}.\n"
    f"{posture} "
    "Follow `AGENTS.md` (already loaded in your system rules—only call `read_file` on "
    "`AGENTS.md` if it is in Touched Files). "
    f"NEVER call `read_file` on {isolated_docs} unless in Touched Files (your sliced "
    "rubric is already below; reading full rubric files breaks lens isolation). "
    "Keep `read_file` calls disciplined: inspect omitted diff files and direct callers/siblings "
    "impacted by this diff, and do not audit unrelated subsystems. "
    "Never call `run_command` (shell commands are disabled in workflow reviewers).\n"
    f"{goal_section}"
    f"{commits_section}"
    f"{prior_fixes_section}\n"
    f"## Your Assigned Lens\n{spec.focus}\n\n"
    f"{spec.rubric_markdown}\n\n"
    f"## Touched Files ({len(bundle.changed_files)})\n{files_block}\n"
    f"{omitted_section}\n"
    f"## Unified Diff\n{diff_note}{diff_block}\n"
    f"{neighborhood_section}\n"
    "Return your structured result via `finish` matching the schema "
    '(`{"findings": []}` if genuinely clean).'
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
    if self.exclude_patterns and any(posix.full_match(pat) for pat in self.exclude_patterns):
      return False
    return any(posix.full_match(pat) for pat in self.patterns)


DEFAULT_SPECIALIST_RULES: dict[str, _PathRule] = {
  "systems-concurrency-math": _PathRule(
    patterns=(
      "crates/*/src/**",
      "crates/*/tests/**",
      "docs/proofs/**",
      "docs/style/03_rust.md",
      "**/worker/**",
      "**/workers/**",
      "**/core_worker/**",
      "**/server/client.ts",
      "**/api.ts",
      "**/*.api.ts",
      "**/*_api.ts",
      "**/viewport.ts",
      "tools/launcher/**",
    ),
  ),
  "ui-layout-css-a11y": _PathRule(
    patterns=(
      "docs/style/04_typescript_html_css.md",
      "**/*.css",
      "**/*.html",
      "**/vite.config.ts",
      "src/**",
      "packages/*/src/**",
      "*-ui/src/**",
    ),
    exclude_patterns=(
      "**/worker/**",
      "**/workers/**",
      "**/core_worker/**",
      "**/server/client.ts",
      "tools/**",
    ),
  ),
  "ci-build-tooling": _PathRule(
    patterns=(
      ".cargo/**",
      ".config/**",
      ".github/**",
      "docs/style/05_python_and_tooling.md",
      "tools/ci/**",
      "tools/tarski/**",
      "tools/tasks/**",
      "tools/vscode-tarski/**",
      ".vscode/**",
      "justfile",
      "knip.json",
      "mise.toml",
      "project.toml",
      "pyproject.toml",
      "tarski.toml",
      "tarski_waivers.toml",
      "rust-toolchain.toml",
      "**/Cargo.toml",
      "**/deny.toml",
      "**/package.json",
      "**/tsconfig*.json",
      "**/vite.config.ts",
      "**/vite_config*.ts",
      ".clippy.toml",
      ".editorconfig",
      ".gitattributes",
      ".gitignore",
      ".oxfmtrc.json",
      ".ruff.toml",
      ".rumdl.toml",
      ".rustfmt.toml",
      ".tombi.toml",
    ),
  ),
  "linters-agentic-meta": _PathRule(
    patterns=(
      "docs/style/**",
      "tools/tarski/**",
      "tools/vscode-tarski/**",
      ".agents/**",
      ".oxlintrc.json",
      "AGENTS.md",
      "project.toml",
      "tarski.toml",
      "tarski_waivers.toml",
    ),
  ),
}


def _scoped_neighborhood(
  spec: LensSpec,
  context: ReviewContext,
  repo_root: Path,
  overlay_rel: str,
) -> list[str]:
  changed_norm = {_normalize_path(path) for path in context.diff_bundle.changed_files}
  focus_norm = {norm for path in context.round2_focus_files if (norm := _normalize_path(path))}
  anchor_paths = focus_norm or changed_norm
  excluded_paths = changed_norm | focus_norm | ({CHECKLIST_REL_PATH, overlay_rel} - {""})
  anchor_parents: set[str] = set()
  watched_dirs: set[str] = set()
  for path in anchor_paths:
    parent = path.rpartition("/")[0]
    watched_dirs.add(parent)
    if parent:
      anchor_parents.add(parent)
    if "/" in parent:
      watched_dirs.add(parent.rpartition("/")[0])

  specialist_rule = _effective_specialist_rules(repo_root).get(spec.lens_id)
  selected: list[str] = []
  for raw_path in context.tracked_files:
    norm = _normalize_path(raw_path)
    if norm in excluded_paths:
      continue
    if specialist_rule is not None and not specialist_rule.matches(norm):
      continue
    file_dir = norm.rpartition("/")[0]
    grandparent_dir = file_dir.rpartition("/")[0]
    is_neighbor = file_dir in watched_dirs or (
      bool(grandparent_dir) and grandparent_dir in anchor_parents
    )
    include_readme = not focus_norm and spec.lens_id == "idioms-tests-docs" and norm == "README.md"
    if is_neighbor or include_readme:
      selected.append(norm)
  return selected


def _effective_specialist_rules(repo_root: Path) -> dict[str, _PathRule]:
  rules = dict(DEFAULT_SPECIALIST_RULES)
  proj_cfg = load_project_review_config(repo_root)
  for spec_id, spec in proj_cfg.specialists.items():
    if spec_id in SPECIALIST_LENS_IDS:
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
      msg = f"Unregistered or malformed lens heading in checklist.md: '{first_line}'"
      raise ValueError(msg)
    lens_id, lens_title = parsed
    if lens_id in lenses:
      msg = f"Duplicate lens heading '{lens_id}' in checklist.md"
      raise ValueError(msg)
    lenses[lens_id] = (lens_title, body)

  missing = [lens_id for lens_id in ALL_LENS_IDS if lens_id not in lenses]
  if missing:
    msg = f"Missing required lens sections in checklist.md: {', '.join(missing)}"
    raise ValueError(msg)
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
    ch.isascii() and (ch.islower() or ch.isdigit() or ch == "-") for ch in lens_id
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
    proj_cfg = load_project_review_config(repo_root)
    if proj_cfg.overlay_path:
      resolved = repo_root / proj_cfg.overlay_path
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
        msg = f"Unknown lens section '{section_id}' in {overlay_path}"
        raise ValueError(msg)
      if section_id in overlays:
        msg = f"Duplicate lens section '{section_id}' in {overlay_path}"
        raise ValueError(msg)
      current_id = section_id
      current_lines = []
    elif current_id is not None:
      current_lines.append(line)
  if current_id is not None:
    overlays[current_id] = "\n".join(current_lines).strip()
  return {key: val for key, val in overlays.items() if val}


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

  focus_suffix = ""
  if context.round2_focus_files:
    focus_items = "\n".join(f"- `{path}`" for path in context.round2_focus_files)
    focus_suffix = (
      "\n### Expanded Round 2 Focus & 1-Hop Dependents "
      "(Inspect Untouched Callers/Contracts via `read_file`)\n"
      f"{focus_items}\n"
    )
  delta_suffix = f"\n{context.pass2_delta_markdown}\n" if context.pass2_delta_markdown else ""
  prior_fixes_section = (
    "\n## Round 2 Convergence & Anti-Bloat Verification (`prior_fixes`)\n"
    "Verify that Round 1's changes resolved real issues cleanly without introducing regressions, "
    "dead leftovers, or speculative defensive ceremony. Focus strictly on the fixes and their "
    'immediate callers; return `{"findings": []}` unless a genuinely reachable defect or Law 2 '
    "bloat exists.\n\n"
    f"{context.prior_fixes}\n"
    f"{focus_suffix}"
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
  for ch in text:
    if ch == "`":
      current += 1
      longest = max(longest, current)
    else:
      current = 0
  return longest


def _normalize_path(path: str) -> str:
  return path.replace("\\", "/").removeprefix("./").lstrip("/")
