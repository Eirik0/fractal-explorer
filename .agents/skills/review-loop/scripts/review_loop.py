"""Parallel fresh-context adversarial code review workflow for fractal-explorer."""

import dataclasses
import json
import subprocess
import sys
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import TypeAlias, cast


AGENTS_SOFT_LIMIT_BYTES = 22_000
AGENTS_HARD_LIMIT_BYTES = 24_000
MAX_INLINE_DIFF_CHARS = 40_000
MAX_UNTRACKED_FILE_BYTES = 100_000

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
          "title": {"type": "string"},
          "why": {"type": "string"},
          "recommendation": {"type": "string"},
          "alternatives": {"type": "array", "items": {"type": "string"}},
        },
        "required": ["disposition", "severity", "file", "title", "why", "recommendation"],
      },
    },
  },
  "required": ["findings"],
}

SEVERITY_RANK = {"high": 0, "medium": 1, "low": 2}

_LogFn: TypeAlias = Callable[..., None]
_PhaseFn: TypeAlias = Callable[[str], None]
_AgentFn: TypeAlias = Callable[..., Awaitable[Mapping[str, object]]]
_ParallelFn: TypeAlias = Callable[
  [Sequence[tuple[str, str]], Callable[[tuple[str, str]], Awaitable[Mapping[str, object]]]],
  Awaitable[list[Mapping[str, object]]],
]


@dataclasses.dataclass(frozen=True)
class _ReviewContext:
  rubric: str
  changed_files: list[str]
  diff_text: str
  scope_note: str


def _git(*git_args: str) -> str:
  return subprocess.check_output(  # noqa: S603
    ["git", *git_args],  # noqa: S607
    text=True,
    encoding="utf-8",
    errors="replace",
  )


def _read_string_arg(raw_args: object, key: str, default: str = "") -> str:
  if not isinstance(raw_args, Mapping):
    return default
  args_map = cast("Mapping[str, object]", raw_args)
  value = args_map.get(key)
  if value is None:
    return default
  text = str(value).strip()
  return text or default


def _collect_changes(base: str) -> tuple[list[str], str]:
  changed_files = [line.strip() for line in _git("diff", "--name-only", base).splitlines() if line.strip()]
  diff_parts = [_git("diff", "--unified=3", base)]

  if ".." not in base:
    untracked = [line.strip() for line in _git("ls-files", "--others", "--exclude-standard").splitlines() if line.strip()]
    for rel_path in untracked:
      if rel_path not in changed_files:
        changed_files.append(rel_path)
      path = Path(rel_path)
      if path.is_file() and path.stat().st_size <= MAX_UNTRACKED_FILE_BYTES:
        body = path.read_text(encoding="utf-8", errors="replace")
        numbered = "\n".join(f"+{line}" for line in body.splitlines())
        diff_parts.append(f"diff --git a/{rel_path} b/{rel_path}\nnew file\n--- /dev/null\n+++ b/{rel_path}\n{numbered}\n")

  return changed_files, "\n".join(part for part in diff_parts if part)


def _check_static_invariants(changed_files: list[str]) -> list[dict[str, str]]:
  issues: list[dict[str, str]] = []

  agents_path = Path("AGENTS.md")
  if agents_path.is_file():
    size = agents_path.stat().st_size
    if size >= AGENTS_HARD_LIMIT_BYTES:
      issues.append(
        {
          "severity": "high",
          "file": "AGENTS.md",
          "title": f"AGENTS.md is {size} bytes (>= {AGENTS_HARD_LIMIT_BYTES}-byte truncation cap)",
          "recommendation": "Trim AGENTS.md strictly below 22,000 bytes so trailing rules are never silently truncated.",
        }
      )
    elif size >= AGENTS_SOFT_LIMIT_BYTES:
      issues.append(
        {
          "severity": "medium",
          "file": "AGENTS.md",
          "title": f"AGENTS.md is {size} bytes (>= {AGENTS_SOFT_LIMIT_BYTES}-byte soft budget)",
          "recommendation": "Compress verbose bullets in AGENTS.md to keep it strictly below 22,000 bytes.",
        }
      )

  for rel_path in changed_files:
    path = Path(rel_path)
    if path.exists() and path.name.lower() == "mod.rs":
      issues.append(
        {
          "severity": "high",
          "file": rel_path,
          "title": "Forbidden mod.rs file introduced",
          "recommendation": "Use Rust 2024 sibling module files (foo.rs alongside foo/bar.rs) instead of mod.rs.",
        }
      )

  return issues


def _write_report(report: Mapping[str, object]) -> None:
  sys.stdout.write(f"{json.dumps(report, indent=2)}\n")
  sys.stdout.flush()


def _build_prompt(lens_title: str, lens_focus: str, context: _ReviewContext) -> str:
  files_block = "\n".join(f"- {path}" for path in context.changed_files)
  if len(context.diff_text) <= MAX_INLINE_DIFF_CHARS:
    diff_block = f"```diff\n{context.diff_text}\n```"
  else:
    preview = context.diff_text[:MAX_INLINE_DIFF_CHARS]
    diff_block = (
      f"Diff exceeds {MAX_INLINE_DIFF_CHARS} chars (showing prefix below; use read_file on touched files as needed):\n"
      f"```diff\n{preview}\n```"
    )

  scope_section = (
    f"\n## Agreed Scope & Explicit Non-Goals (Do Not Re-Litigate)\n{context.scope_note}\n" if context.scope_note else ""
  )

  return (
    f"You are the fresh-context **{lens_title}** for `fractal-explorer`.\n"
    "Assume the author missed subtle bugs, race conditions, dead leftovers, or simplifications. "
    "Read `AGENTS.md` if needed, inspect surrounding callers/siblings of modified files with `read_file` (or read-only "
    "`git grep` via `run_command` if needed) whenever boundaries or state ownership changed, and evaluate strictly through "
    "your assigned lens.\n"
    f"{scope_section}\n"
    f"## Your Assigned Lens\n{lens_focus}\n\n"
    f"{context.rubric}\n\n"
    f"## Touched Files ({len(context.changed_files)})\n{files_block}\n\n"
    f"## Unified Diff\n{diff_block}\n\n"
    'Return your structured result via `finish` matching the schema (`{"findings": []}` if genuinely clean).'
  )


def _build_review_context(changed_files: list[str], diff_text: str, scope_note: str) -> _ReviewContext:
  return _ReviewContext(
    rubric=Path(".agents/skills/review-loop/references/checklist.md").read_text(encoding="utf-8"),
    changed_files=changed_files,
    diff_text=diff_text,
    scope_note=scope_note,
  )


async def run_review(runtime: Mapping[str, object]) -> None:
  """Run the parallel fresh-context review workflow using host primitives from runtime."""
  log = cast("_LogFn", runtime["log"])
  phase = cast("_PhaseFn", runtime["phase"])
  agent = cast("_AgentFn", runtime["agent"])
  parallel = cast("_ParallelFn", runtime["parallel"])

  raw_args = runtime.get("args")
  base_ref = _read_string_arg(raw_args, "base", default="HEAD")
  scope_note = _read_string_arg(raw_args, "scope_note")

  phase("Collect Diff & Static Checks")
  changed_files, diff_text = _collect_changes(base_ref)
  static_issues = _check_static_invariants(changed_files)
  log(f"Base={base_ref}, touched_files={len(changed_files)}, diff_chars={len(diff_text)}, static_issues={len(static_issues)}")

  if not changed_files:
    status = "action_required" if static_issues else "clean"
    _write_report(
      {
        "status": status,
        "touched_files": [],
        "static_issues": static_issues,
        "auto_fix": [],
        "needs_decision": [],
      }
    )
    return

  context = _build_review_context(changed_files, diff_text, scope_note)
  lenses: list[tuple[str, str]] = [
    (
      "Systems & Lifecycle Reviewer",
      "Focus strictly on **Lens 1 (Systems, Concurrency, Math, & Lifecycle Races)** and the Classification Contract.",
    ),
    (
      "Simplification & Layering Reviewer",
      "Focus strictly on **Lens 2 (Relentless Simplification & Strict Layering)** and the Classification Contract.",
    ),
    (
      "Idioms, Comments, & UX Reviewer",
      "Focus strictly on **Lens 3 (Encapsulation, Idioms, Comment Hygiene, & UX)** and the Classification Contract.",
    ),
  ]

  def _spawn_lens(item: tuple[str, str]) -> Awaitable[Mapping[str, object]]:
    return agent(
      _build_prompt(item[0], item[1], context),
      schema=FINDING_SCHEMA,
      role=item[0],
      type_name="research",
    )

  phase("Parallel Fresh-Context Reviews")
  results = await parallel(lenses, _spawn_lens)

  phase("Aggregate Findings")
  seen_keys: set[tuple[str, str]] = set()
  auto_fix: list[dict[str, object]] = []
  needs_decision: list[dict[str, object]] = []

  for lens_info, res in zip(lenses, results, strict=True):
    raw_findings = res.get("findings")
    if not isinstance(raw_findings, list):
      continue
    for raw_finding in cast("list[object]", raw_findings):
      if not isinstance(raw_finding, Mapping):
        continue
      finding = cast("Mapping[str, object]", raw_finding)
      finding_key = (str(finding.get("file", "")), str(finding.get("title", "")).lower())
      if finding_key in seen_keys:
        continue
      seen_keys.add(finding_key)
      enriched: dict[str, object] = {"reviewer": lens_info[0], **finding}
      if finding.get("disposition") == "needs_decision":
        needs_decision.append(enriched)
      else:
        auto_fix.append(enriched)

  auto_fix.sort(key=lambda item: SEVERITY_RANK.get(str(item.get("severity", "low")), 3))
  needs_decision.sort(key=lambda item: SEVERITY_RANK.get(str(item.get("severity", "low")), 3))

  status = "clean" if not (static_issues or auto_fix or needs_decision) else "action_required"
  log(f"Review complete: status={status}, auto_fix={len(auto_fix)}, needs_decision={len(needs_decision)}")

  _write_report(
    {
      "status": status,
      "touched_files": changed_files,
      "static_issues": static_issues,
      "auto_fix": auto_fix,
      "needs_decision": needs_decision,
    }
  )
