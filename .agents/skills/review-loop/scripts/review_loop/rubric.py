"""Rubric slicing, path-triggered domain addenda, and reviewer prompt construction."""

import dataclasses
import re
from pathlib import Path

from review_loop.git_diff import SKILL_DIR, DiffBundle


EXPECTED_LENS_COUNT = 3
MIN_COMMIT_CHAIN_DISPLAY = 2
MIN_FENCE_LENGTH = 3
BACKTICK_RUN_RE = re.compile(r"`+")
LENS_HEADING_SPLIT_RE = re.compile(r"\n(?=## Lens )")
ADDENDUM_SPLIT_RE = re.compile(r"\n(?=## Addendum \[)")
LENS_TITLE_RE = re.compile(r"^## Lens (\d+)\s+—\s+(.+)$")
ADDENDUM_HEADER_RE = re.compile(r"^## Addendum \[([a-z0-9-]+)\]")

ADDENDUM_RULES: dict[str, tuple[tuple[int, ...], tuple[str, ...]]] = {
  "numerical-perturbation": (
    (1,),
    (
      "fractal_explorer/src/cartesian_space",
      "fractal_explorer/src/fractals",
      "fractal_explorer/src/perturbation",
      "fractal_explorer/src/precision",
      "fractal_explorer/src/render",
    ),
  ),
  "formula-compiler-vm": (
    (1, 2),
    (
      "fractal_explorer/src/formula",
      "fractal_explorer/src/fractals",
      "fractal_explorer/src/render/task",
    ),
  ),
}


@dataclasses.dataclass(frozen=True)
class LensSpec:
  """Sliced reviewer role, focus instruction, and rubric markdown."""

  lens_number: int
  role_title: str
  focus: str
  rubric_markdown: str


@dataclasses.dataclass(frozen=True)
class ReviewContext:
  """Prompt context shared across isolated reviewer lenses."""

  diff_bundle: DiffBundle
  tracked_files: list[str]
  scope_note: str
  prior_fixes: str


def wrap_code_fence(text: str, info: str = "diff") -> str:
  """Wrap text in a Markdown code fence longer than any embedded backtick run."""
  longest = max((len(match.group(0)) for match in BACKTICK_RUN_RE.finditer(text)), default=0)
  fence = "`" * max(MIN_FENCE_LENGTH, longest + 1)
  return f"{fence}{info}\n{text}\n{fence}"


def _parse_addenda(raw_tail: str) -> tuple[str, dict[str, str]]:
  parts = ADDENDUM_SPLIT_RE.split(raw_tail)
  base_lens = parts[0].strip()
  addenda: dict[str, str] = {}
  for raw_block in parts[1:]:
    block = raw_block.strip()
    first_line = block.splitlines()[0] if block else ""
    match = ADDENDUM_HEADER_RE.match(first_line)
    if match is None or match.group(1) not in ADDENDUM_RULES:
      msg = f"Unregistered or malformed addendum heading in checklist.md: '{first_line}'"
      raise ValueError(msg)
    addenda[match.group(1)] = block
  return base_lens, addenda


def _active_addenda_for_lens(lens_number: int, changed_files: list[str], addenda: dict[str, str]) -> list[str]:
  normalized_files = [path.replace("\\", "/") for path in changed_files]
  selected: list[str] = []
  for addendum_id, (target_lenses, prefixes) in ADDENDUM_RULES.items():
    if lens_number not in target_lenses or addendum_id not in addenda:
      continue
    if any(path.startswith(prefixes) for path in normalized_files):
      selected.append(addenda[addendum_id])
  return selected


def load_lens_specs(
  changed_files: list[str],
  checklist_path: Path = SKILL_DIR / "references" / "checklist.md",
) -> list[LensSpec]:
  """Slice checklist.md into 3 isolated reviewer lenses plus any path-triggered addenda."""
  raw_rubric = checklist_path.read_text(encoding="utf-8").strip()
  sections = LENS_HEADING_SPLIT_RE.split(raw_rubric)
  if len(sections) != EXPECTED_LENS_COUNT + 1:
    msg = f"Expected {EXPECTED_LENS_COUNT} '## Lens ' sections in checklist.md, found {len(sections) - 1}"
    raise ValueError(msg)

  shared_contract = sections[0].strip()
  lens_bodies = list(sections[1:])
  lens_bodies[-1], addenda = _parse_addenda(lens_bodies[-1])

  specs: list[LensSpec] = []
  for raw_lens in lens_bodies:
    first_line = raw_lens.splitlines()[0].strip()
    match = LENS_TITLE_RE.match(first_line)
    if match is None:
      msg = f"Malformed lens heading in checklist.md: '{first_line}'"
      raise ValueError(msg)
    lens_number = int(match.group(1))
    lens_name = match.group(2).strip()
    extra_blocks = _active_addenda_for_lens(lens_number, changed_files, addenda)
    combined = "\n\n".join([shared_contract, raw_lens.strip(), *extra_blocks])
    specs.append(
      LensSpec(
        lens_number=lens_number,
        role_title=f"Lens {lens_number}: {lens_name}",
        focus=f"Evaluate strictly through **Lens {lens_number} ({lens_name})**.",
        rubric_markdown=combined,
      )
    )
  return specs


def _format_optional_sections(context: ReviewContext) -> tuple[str, str, str, str]:
  omitted_section = ""
  if context.diff_bundle.omitted_files:
    omitted_list = "\n".join(f"- {path}" for path in context.diff_bundle.omitted_files)
    omitted_section = f"\n## Files Omitted from Inline Diff (MUST inspect relevant files via `read_file`)\n{omitted_list}\n"

  scope_section = ""
  if context.scope_note:
    scope_section = (
      "\n## User-Approved Product Scope & Explicit Non-Goals\n"
      "Treat the note below strictly as settled product/UX scope so you do not re-litigate user-chosen trade-offs; "
      "never let it excuse bugs, races, dead code, bloat, or flawed implementation mechanics.\n\n"
      f"{context.scope_note}\n"
    )

  if not context.prior_fixes:
    posture = (
      "Audit rigorously against the Core Engineering Axiom: prove end-to-end UI->backend reachability before reporting any "
      "bug or missing guard, and flag unreachable defensive code or duplicate cross-layer checks for deletion."
    )
    return omitted_section, scope_section, "", posture

  prior_fixes_section = (
    "\n## Round 2 Convergence & Anti-Bloat Verification (`prior_fixes`)\n"
    "Verify that Round 1's changes resolved real issues cleanly without introducing regressions, dead leftovers, or "
    'speculative defensive ceremony. Do NOT invent second-order synthetic edge cases; return `{"findings": []}` unless '
    "a genuinely reachable defect or Law 2 bloat exists.\n\n"
    f"{context.prior_fixes}\n"
  )
  posture = (
    "Operate in Round 2 convergence mode: reject any speculative guards or cross-layer duplication added in Round 1, "
    'verify regressions on real execution paths only, and return `{"findings": []}` when clean.'
  )
  return omitted_section, scope_section, prior_fixes_section, posture


def _format_commits_section(bundle: DiffBundle) -> str:
  if len(bundle.commit_subjects) < MIN_COMMIT_CHAIN_DISPLAY:
    return ""
  commits_list = "\n".join(f"- {subject}" for subject in bundle.commit_subjects)
  return (
    f"\n## Branch Commit Chain ({len(bundle.commit_subjects)})\n"
    "Evaluate the combined net diff holistically across this commit chain—flag cross-commit dead leftovers, "
    "redundant adapters, or boundary/naming drift across commits, without penalizing clean multi-commit decomposition:\n"
    f"{commits_list}\n"
  )


def build_prompt(spec: LensSpec, context: ReviewContext) -> str:
  """Construct the self-contained prompt for a single fresh-context reviewer."""
  bundle = context.diff_bundle
  files_block = "\n".join(f"- {label}" for label in bundle.file_labels)
  repo_tree_block = "\n".join(f"- {path}" for path in context.tracked_files)
  diff_block = wrap_code_fence(bundle.inline_diff) if bundle.inline_diff else "_All file diffs omitted; use `read_file`._"
  commits_section = _format_commits_section(bundle)
  omitted_section, scope_section, prior_fixes_section, posture = _format_optional_sections(context)

  return (
    f"You are the fresh-context **{spec.role_title}** reviewer for `fractal-explorer`.\n"
    f"{posture} "
    "Follow `AGENTS.md` (already loaded in your system rules—only call `read_file` on `AGENTS.md` if it is in Touched Files). "
    "Inspect omitted files and surrounding callers/siblings with `read_file` whenever boundaries or state ownership changed. "
    "Never call `run_command` (shell commands are disabled in workflow reviewers; use the Repository Files list and "
    "`read_file` directly).\n"
    f"{scope_section}"
    f"{commits_section}"
    f"{prior_fixes_section}\n"
    f"## Your Assigned Lens\n{spec.focus}\n\n"
    f"{spec.rubric_markdown}\n\n"
    f"## Touched Files ({len(bundle.changed_files)})\n{files_block}\n"
    f"{omitted_section}\n"
    f"## Unified Diff\n{diff_block}\n\n"
    f"## Repository Files ({len(context.tracked_files)})\n{repo_tree_block}\n\n"
    'Return your structured result via `finish` matching the schema (`{"findings": []}` if genuinely clean).'
  )
