"""Async orchestration entrypoint for the fresh-context adversarial review workflow."""

import json
import sys
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop.deduplicate import FINDING_SCHEMA, aggregate_findings
from review_loop.git_diff import DEFAULT_REPO_ROOT, collect_changes, run_git
from review_loop.rubric import LensSpec, ReviewContext, build_prompt, load_lens_specs
from review_loop.static_checks import check_static_invariants


VALID_MODELS = frozenset({"inherit", "flash_lite", "flash", "pro"})

type _LogFn = Callable[..., None]
type _PhaseFn = Callable[[str], None]
type _AgentFn = Callable[..., Awaitable[Mapping[str, object]]]
type _ParallelFn = Callable[
  [Sequence[LensSpec], Callable[[LensSpec], Awaitable[Mapping[str, object]]]],
  Awaitable[list[Mapping[str, object]]],
]


def _read_string_arg(raw_args: object, key: str, default: str = "") -> str:
  if not isinstance(raw_args, Mapping):
    return default
  args_map = cast("Mapping[str, object]", raw_args)
  value = args_map.get(key)
  if value is None:
    return default
  text = str(value).strip()
  return text or default


def _write_report(report: Mapping[str, object]) -> None:
  sys.stdout.write(f"{json.dumps(report, indent=2)}\n")
  sys.stdout.flush()


async def run_review(runtime: Mapping[str, object], repo_root: Path = DEFAULT_REPO_ROOT) -> None:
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
  diff_bundle = collect_changes(base_ref, repo_root=repo_root)
  static_issues = check_static_invariants(repo_root=repo_root, check_branch=diff_bundle.targets_worktree)
  log(
    f"Base={base_ref}, model={model}, touched_files={len(diff_bundle.changed_files)}, "
    f"inline_diff_chars={len(diff_bundle.inline_diff)}, omitted_files={len(diff_bundle.omitted_files)}, "
    f"commits={len(diff_bundle.commit_subjects)}, static_issues={len(static_issues)}"
  )

  if not diff_bundle.inline_diff and not diff_bundle.omitted_files:
    status = "action_required" if static_issues else "clean"
    _write_report(
      {
        "status": status,
        "touched_files": diff_bundle.changed_files,
        "omitted_files": [],
        "static_issues": static_issues,
        "auto_fix": [],
        "needs_decision": [],
      }
    )
    return

  tracked_files = [line for line in run_git(repo_root, "ls-files", "-z").split("\0") if line]
  context = ReviewContext(
    diff_bundle=diff_bundle,
    tracked_files=tracked_files,
    scope_note=scope_note,
    prior_fixes=prior_fixes,
  )
  lenses = load_lens_specs(diff_bundle.changed_files)

  def _spawn_lens(spec: LensSpec) -> Awaitable[Mapping[str, object]]:
    return agent(
      build_prompt(spec, context),
      schema=FINDING_SCHEMA,
      role=spec.role_title,
      type_name="research",
      model=model,
    )

  phase("Parallel Fresh-Context Reviews")
  results = await parallel(lenses, _spawn_lens)

  phase("Aggregate Findings")
  auto_fix, needs_decision = aggregate_findings(lenses, results, repo_root=repo_root)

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
