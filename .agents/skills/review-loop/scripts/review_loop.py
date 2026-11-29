"""Parallel fresh-context adversarial code review workflow for fractal-explorer."""

import dataclasses
import json
import re
import subprocess
import sys
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import TypeAlias, cast


RULE_SOFT_LIMIT_BYTES = 22_000
RULE_HARD_LIMIT_BYTES = 24_000
MAX_INLINE_DIFF_CHARS = 65_000
MAX_UNTRACKED_FILE_BYTES = 100_000
BINARY_PROBE_BYTES = 8_192
MIN_FENCE_LENGTH = 3
EXPECTED_LENS_COUNT = 3
MIN_STATUS_COLUMNS = 2
RENAME_STATUS_COLUMNS = 3

LOCKFILE_NAMES = frozenset({"Cargo.lock", "package-lock.json"})
VALID_MODELS = frozenset({"inherit", "flash_lite", "flash", "pro"})
CORE_RUST_PREFIXES = (
  "fractal_explorer/src/cartesian_space",
  "fractal_explorer/src/fractals",
  "fractal_explorer/src/palette",
  "fractal_explorer/src/render",
  "fractal_explorer/src/safe_image",
  "fractal_explorer/src/thread_worker",
)
FOUNDATIONAL_RUST_PREFIXES = (
  "fractal_explorer/src/cartesian_space",
  "fractal_explorer/src/palette",
  "fractal_explorer/src/safe_image",
  "fractal_explorer/src/thread_worker",
)
FORBIDDEN_CORE_RUST_RE = re.compile(r"\b(?:serde|axum|crate::(?:api|assets|frame_encoder))\b")
FORBIDDEN_FOUNDATIONAL_RUST_RE = re.compile(r"\bcrate::(?:fractals|render)\b")
DIFF_FILE_SPLIT_RE = re.compile(r"(?m)^(?=diff --git )")
DIFF_HEADER_PATH_RE = re.compile(r"^diff --git a/(.+?) b/(.+)$", re.MULTILINE)
BACKTICK_RUN_RE = re.compile(r"`+")
LENS_HEADING_SPLIT_RE = re.compile(r"\n(?=## Lens )")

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
          "reachability": {"type": "string"},
          "why": {"type": "string"},
          "recommendation": {"type": "string"},
          "alternatives": {"type": "array", "items": {"type": "string"}},
        },
        "required": ["disposition", "severity", "file", "title", "reachability", "why", "recommendation"],
      },
    },
  },
  "required": ["findings"],
}

SEVERITY_RANK = {"high": 0, "medium": 1, "low": 2}

_LogFn: TypeAlias = Callable[..., None]
_PhaseFn: TypeAlias = Callable[[str], None]
_AgentFn: TypeAlias = Callable[..., Awaitable[Mapping[str, object]]]
_LensSpec: TypeAlias = tuple[str, str, str]
_ParallelFn: TypeAlias = Callable[
  [Sequence[_LensSpec], Callable[[_LensSpec], Awaitable[Mapping[str, object]]]],
  Awaitable[list[Mapping[str, object]]],
]


@dataclasses.dataclass(frozen=True)
class _DiffBundle:
  changed_files: list[str]
  file_labels: list[str]
  inline_diff: str
  omitted_files: list[str]


@dataclasses.dataclass(frozen=True)
class _ReviewContext:
  diff_bundle: _DiffBundle
  tracked_files: list[str]
  scope_note: str
  prior_fixes: str


def _git(*git_args: str) -> str:
  return subprocess.check_output(  # noqa: S603
    ["git", "-c", "core.quotePath=false", *git_args],  # noqa: S607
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


def _parse_name_status(base: str) -> tuple[list[str], list[str]]:
  changed_files: list[str] = []
  file_labels: list[str] = []
  for raw_line in _git("diff", "--name-status", base).splitlines():
    parts = raw_line.strip().split("\t")
    if len(parts) < MIN_STATUS_COLUMNS:
      continue
    status = parts[0]
    if status.startswith("R") and len(parts) >= RENAME_STATUS_COLUMNS:
      old_path, new_path = parts[1], parts[2]
      changed_files.append(new_path)
      file_labels.append(f"{new_path} (renamed from {old_path})")
    elif status.startswith("D"):
      changed_files.append(parts[1])
      file_labels.append(f"{parts[1]} (deleted)")
    elif status.startswith("A"):
      changed_files.append(parts[1])
      file_labels.append(f"{parts[1]} (added)")
    else:
      changed_files.append(parts[1])
      file_labels.append(parts[1])
  return changed_files, file_labels


def _format_untracked_chunk(rel_path: str) -> tuple[str, bool]:
  path = Path(rel_path)
  if not path.is_file():
    return "", False
  if path.name in LOCKFILE_NAMES:
    return f"diff --git a/{rel_path} b/{rel_path}\nnew file [lockfile omitted]\n", False
  size = path.stat().st_size
  if size > MAX_UNTRACKED_FILE_BYTES:
    return (
      f"diff --git a/{rel_path} b/{rel_path}\nnew file ({size} bytes > {MAX_UNTRACKED_FILE_BYTES}; inspect via read_file)\n",
      True,
    )
  raw = path.read_bytes()
  if b"\x00" in raw[:BINARY_PROBE_BYTES]:
    return f"diff --git a/{rel_path} b/{rel_path}\nnew binary file ({len(raw)} bytes)\n", False
  lines = raw.decode("utf-8", errors="replace").splitlines()
  numbered = "\n".join(f"+{line}" for line in lines)
  header = f"diff --git a/{rel_path} b/{rel_path}\nnew file\n--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,{len(lines)} @@\n"
  return f"{header}{numbered}\n", False


def _extract_chunk_path(chunk: str) -> str:
  match = DIFF_HEADER_PATH_RE.match(chunk)
  return match.group(2) if match else ""


def _diff_sort_key(item: tuple[str, str]) -> tuple[int, str]:
  rel_path = item[0]
  is_doc_or_ci = rel_path.endswith((".md", ".yaml", ".yml"))
  return (1 if is_doc_or_ci else 0, rel_path)


def _is_readable_text_file(rel_path: str) -> bool:
  path = Path(rel_path)
  if path.name in LOCKFILE_NAMES or not path.is_file():
    return False
  with path.open("rb") as handle:
    sample = handle.read(BINARY_PROBE_BYTES)
  return b"\x00" not in sample


def _collect_changes(base: str) -> _DiffBundle:
  changed_files, file_labels = _parse_name_status(base)
  raw_diff = _git("diff", "--unified=3", base)
  per_file_chunks: list[tuple[str, str]] = []
  omitted_files: list[str] = []

  for raw_chunk in DIFF_FILE_SPLIT_RE.split(raw_diff):
    chunk = raw_chunk.strip()
    if not chunk:
      continue
    rel_path = _extract_chunk_path(chunk)
    if Path(rel_path).name not in LOCKFILE_NAMES:
      per_file_chunks.append((rel_path, chunk))

  if ".." not in base:
    untracked = [line.strip() for line in _git("ls-files", "--others", "--exclude-standard").splitlines() if line.strip()]
    for rel_path in untracked:
      if rel_path not in changed_files:
        changed_files.append(rel_path)
        file_labels.append(f"{rel_path} (untracked)")
      chunk, omitted = _format_untracked_chunk(rel_path)
      if chunk and Path(rel_path).name not in LOCKFILE_NAMES:
        per_file_chunks.append((rel_path, chunk.strip()))
      if omitted and _is_readable_text_file(rel_path):
        omitted_files.append(rel_path)

  inline_parts: list[str] = []
  used_chars = 0
  for rel_path, chunk in sorted(per_file_chunks, key=_diff_sort_key):
    addition = len(chunk) + 2
    if used_chars + addition <= MAX_INLINE_DIFF_CHARS:
      inline_parts.append(chunk)
      used_chars += addition
    elif rel_path and rel_path not in omitted_files and _is_readable_text_file(rel_path):
      omitted_files.append(rel_path)

  return _DiffBundle(
    changed_files=changed_files,
    file_labels=file_labels,
    inline_diff="\n\n".join(inline_parts),
    omitted_files=omitted_files,
  )


def _check_static_invariants(changed_files: list[str]) -> list[dict[str, str]]:
  issues: list[dict[str, str]] = []

  agents_path = Path("AGENTS.md")
  if agents_path.is_file():
    size = agents_path.stat().st_size
    if size >= RULE_HARD_LIMIT_BYTES:
      issues.append(
        {
          "severity": "high",
          "file": "AGENTS.md",
          "title": f"AGENTS.md is {size} bytes (>= {RULE_HARD_LIMIT_BYTES}-byte truncation cap)",
          "recommendation": f"Trim AGENTS.md strictly below {RULE_SOFT_LIMIT_BYTES} bytes to avoid silent truncation.",
        }
      )
    elif size >= RULE_SOFT_LIMIT_BYTES:
      issues.append(
        {
          "severity": "medium",
          "file": "AGENTS.md",
          "title": f"AGENTS.md is {size} bytes (>= {RULE_SOFT_LIMIT_BYTES}-byte soft budget)",
          "recommendation": f"Compress verbose bullets in AGENTS.md to keep it strictly below {RULE_SOFT_LIMIT_BYTES} bytes.",
        }
      )

  for rel_path in changed_files:
    normalized = rel_path.replace("\\", "/")
    path = Path(rel_path)
    if path.exists() and path.name.lower() == "mod.rs":
      issues.append(
        {
          "severity": "high",
          "file": normalized,
          "title": "Forbidden mod.rs file introduced",
          "recommendation": "Use Rust 2024 sibling module files (foo.rs alongside foo/bar.rs) instead of mod.rs.",
        }
      )
    if normalized.startswith(CORE_RUST_PREFIXES) and normalized.endswith(".rs") and path.is_file():
      code_lines = [line.split("//", 1)[0] for line in path.read_text(encoding="utf-8", errors="replace").splitlines()]
      if any(FORBIDDEN_CORE_RUST_RE.search(line) for line in code_lines):
        issues.append(
          {
            "severity": "high",
            "file": normalized,
            "title": "Core Rust domain module references wire/HTTP layer (Law 3 violation)",
            "recommendation": "Move serde, axum, api, assets, and frame_encoder dependencies to the wire boundary.",
          }
        )
      if normalized.startswith(FOUNDATIONAL_RUST_PREFIXES) and any(
        FORBIDDEN_FOUNDATIONAL_RUST_RE.search(line) for line in code_lines
      ):
        issues.append(
          {
            "severity": "high",
            "file": normalized,
            "title": "Foundational Rust module depends upward on fractals or render (Law 3 violation)",
            "recommendation": "Keep foundational modules independent of fractals and render.",
          }
        )

  return issues


def _wrap_code_fence(text: str, info: str = "diff") -> str:
  longest = max((len(match.group(0)) for match in BACKTICK_RUN_RE.finditer(text)), default=0)
  fence = "`" * max(MIN_FENCE_LENGTH, longest + 1)
  return f"{fence}{info}\n{text}\n{fence}"


def _load_lens_specs() -> list[_LensSpec]:
  raw_rubric = Path(".agents/skills/review-loop/references/checklist.md").read_text(encoding="utf-8")
  sections = LENS_HEADING_SPLIT_RE.split(raw_rubric.strip())
  if len(sections) != EXPECTED_LENS_COUNT + 1:
    msg = f"Expected {EXPECTED_LENS_COUNT} '## Lens ' sections in checklist.md, found {len(sections) - 1}"
    raise ValueError(msg)

  shared_contract = sections[0].strip()
  titles_and_focus = [
    (
      "Systems & Lifecycle Reviewer",
      "Evaluate strictly through **Lens 1 (Systems, Concurrency, Math, & Lifecycle Races)**.",
    ),
    (
      "Simplification & Layering Reviewer",
      "Evaluate strictly through **Lens 2 (Relentless Simplification & Strict Layering)**.",
    ),
    (
      "Idioms, Comments, & UX Reviewer",
      "Evaluate strictly through **Lens 3 (Encapsulation, Idioms, Comment Hygiene, & UX)**.",
    ),
  ]
  return [
    (title, focus, f"{shared_contract}\n\n{lens_body.strip()}")
    for (title, focus), lens_body in zip(titles_and_focus, sections[1:], strict=True)
  ]


def _build_prompt(spec: _LensSpec, context: _ReviewContext) -> str:
  lens_title, lens_focus, lens_rubric = spec
  bundle = context.diff_bundle
  files_block = "\n".join(f"- {label}" for label in bundle.file_labels)
  repo_tree_block = "\n".join(f"- {path}" for path in context.tracked_files)
  diff_block = _wrap_code_fence(bundle.inline_diff) if bundle.inline_diff else "_All file diffs omitted; use `read_file`._"

  omitted_section = ""
  if bundle.omitted_files:
    omitted_list = "\n".join(f"- {path}" for path in bundle.omitted_files)
    omitted_section = f"\n## Files Omitted from Inline Diff (MUST inspect relevant files via `read_file`)\n{omitted_list}\n"

  scope_section = ""
  if context.scope_note:
    scope_section = (
      "\n## User-Approved Product Scope & Explicit Non-Goals\n"
      "Treat the note below strictly as settled product/UX scope so you do not re-litigate user-chosen trade-offs; "
      "never let it excuse bugs, races, dead code, bloat, or flawed implementation mechanics.\n\n"
      f"{context.scope_note}\n"
    )

  prior_fixes_section = ""
  posture = (
    "Audit rigorously against the Core Engineering Axiom: prove end-to-end UI->backend reachability before reporting any "
    "bug or missing guard, and flag unreachable defensive code or duplicate cross-layer checks for deletion."
  )
  if context.prior_fixes:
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

  return (
    f"You are the fresh-context **{lens_title}** for `fractal-explorer`.\n"
    f"{posture} "
    "Follow `AGENTS.md` (already loaded in your system rules—only call `read_file` on `AGENTS.md` if it is in Touched Files). "
    "Inspect omitted files and surrounding callers/siblings with `read_file` whenever boundaries or state ownership changed. "
    "Never call `run_command` (shell commands are disabled in workflow reviewers; use the Repository Files list and "
    "`read_file` directly).\n"
    f"{scope_section}"
    f"{prior_fixes_section}\n"
    f"## Your Assigned Lens\n{lens_focus}\n\n"
    f"{lens_rubric}\n\n"
    f"## Touched Files ({len(bundle.changed_files)})\n{files_block}\n"
    f"{omitted_section}\n"
    f"## Unified Diff\n{diff_block}\n\n"
    f"## Repository Files ({len(context.tracked_files)})\n{repo_tree_block}\n\n"
    'Return your structured result via `finish` matching the schema (`{"findings": []}` if genuinely clean).'
  )


def _normalize_file_key(raw_file: str) -> str:
  cleaned = raw_file.strip().replace("\\", "/").removeprefix("./")
  return cleaned.split(":", 1)[0]


def _finding_sort_key(entry: Mapping[str, object]) -> tuple[int, str, str]:
  return (
    SEVERITY_RANK.get(str(entry.get("severity", "low")), 3),
    str(entry.get("file", "")),
    str(entry.get("title", "")),
  )


def _aggregate_findings(
  lenses: Sequence[_LensSpec],
  results: Sequence[Mapping[str, object]],
) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
  merged: dict[tuple[str, str], dict[str, object]] = {}

  for lens_spec, res in zip(lenses, results, strict=True):
    raw_findings = res.get("findings")
    if not isinstance(raw_findings, list):
      continue
    for raw_finding in cast("list[object]", raw_findings):
      if not isinstance(raw_finding, Mapping):
        continue
      finding = cast("Mapping[str, object]", raw_finding)
      key = (_normalize_file_key(str(finding.get("file", ""))), str(finding.get("title", "")).strip().lower())
      existing = merged.get(key)
      if existing is None:
        merged[key] = {"reviewer": lens_spec[0], **finding}
        continue
      new_sev = str(finding.get("severity", "low"))
      old_sev = str(existing.get("severity", "low"))
      if SEVERITY_RANK.get(new_sev, 3) < SEVERITY_RANK.get(old_sev, 3):
        existing["severity"] = new_sev
      if finding.get("disposition") == "needs_decision":
        existing["disposition"] = "needs_decision"
        if finding.get("alternatives") and not existing.get("alternatives"):
          existing["alternatives"] = finding["alternatives"]

  auto_fix: list[dict[str, object]] = []
  needs_decision: list[dict[str, object]] = []
  for item in merged.values():
    if item.get("disposition") == "needs_decision":
      needs_decision.append(item)
    else:
      auto_fix.append(item)

  auto_fix.sort(key=_finding_sort_key)
  needs_decision.sort(key=_finding_sort_key)
  return auto_fix, needs_decision


def _write_report(report: Mapping[str, object]) -> None:
  sys.stdout.write(f"{json.dumps(report, indent=2)}\n")
  sys.stdout.flush()


async def run_review(runtime: Mapping[str, object]) -> None:
  """Run the parallel fresh-context review workflow using host primitives from runtime."""
  log = cast("_LogFn", runtime["log"])
  phase = cast("_PhaseFn", runtime["phase"])
  agent = cast("_AgentFn", runtime["agent"])
  parallel = cast("_ParallelFn", runtime["parallel"])

  raw_args = runtime.get("args")
  base_ref = _read_string_arg(raw_args, "base", default="HEAD")
  scope_note = _read_string_arg(raw_args, "scope_note")
  prior_fixes = _read_string_arg(raw_args, "prior_fixes")
  model = _read_string_arg(raw_args, "model", default="inherit")
  if model not in VALID_MODELS:
    msg = f"Invalid model '{model}'; expected one of {sorted(VALID_MODELS)}"
    raise ValueError(msg)

  phase("Collect Diff & Static Checks")
  diff_bundle = _collect_changes(base_ref)
  static_issues = _check_static_invariants(diff_bundle.changed_files)
  log(
    f"Base={base_ref}, model={model}, touched_files={len(diff_bundle.changed_files)}, "
    f"inline_diff_chars={len(diff_bundle.inline_diff)}, omitted_files={len(diff_bundle.omitted_files)}, "
    f"static_issues={len(static_issues)}"
  )

  if not diff_bundle.changed_files:
    status = "action_required" if static_issues else "clean"
    _write_report(
      {
        "status": status,
        "touched_files": [],
        "omitted_files": [],
        "static_issues": static_issues,
        "auto_fix": [],
        "needs_decision": [],
      }
    )
    return

  tracked_files = [line.strip() for line in _git("ls-files").splitlines() if line.strip()]
  context = _ReviewContext(
    diff_bundle=diff_bundle,
    tracked_files=tracked_files,
    scope_note=scope_note,
    prior_fixes=prior_fixes,
  )
  lenses = _load_lens_specs()

  def _spawn_lens(spec: _LensSpec) -> Awaitable[Mapping[str, object]]:
    return agent(
      _build_prompt(spec, context),
      schema=FINDING_SCHEMA,
      role=spec[0],
      type_name="research",
      model=model,
    )

  phase("Parallel Fresh-Context Reviews")
  results = await parallel(lenses, _spawn_lens)

  phase("Aggregate Findings")
  auto_fix, needs_decision = _aggregate_findings(lenses, results)

  status = "action_required" if (static_issues or auto_fix or needs_decision) else "clean"
  log(f"Review complete: status={status}, auto_fix={len(auto_fix)}, needs_decision={len(needs_decision)}")

  _write_report(
    {
      "status": status,
      "touched_files": diff_bundle.changed_files,
      "omitted_files": diff_bundle.omitted_files,
      "static_issues": static_issues,
      "auto_fix": auto_fix,
      "needs_decision": needs_decision,
    }
  )
