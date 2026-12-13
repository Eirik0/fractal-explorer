"""Async orchestration entrypoint for the dual-mode fresh-context adversarial review workflow."""

import dataclasses
import json
import sys
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop.arbiter import (
  ARBITER_ROLE_TITLE,
  ARBITER_SCHEMA,
  MACRO_LENS_ID,
  MACRO_ROLE_TITLE,
  MACRO_SCHEMA,
  Stage1Candidates,
  apply_arbitration,
  build_arbiter_prompt,
  build_macro_prompt,
  index_stage1_candidates,
  resolve_review_scope,
  should_run_arbiter,
  should_run_macro_critic,
)
from review_loop.decoders import load_json_value, raw_decode_json_value
from review_loop.deduplicate import FINDING_SCHEMA, aggregate_findings
from review_loop.digest import StructuralDigest, build_structural_digest
from review_loop.git_diff import (
  DEFAULT_REPO_ROOT,
  DiffBundle,
  collect_changes,
  has_commits_ahead_of_default,
  run_git,
)
from review_loop.rubric import LensSpec, ReviewContext, build_prompt, load_lens_specs
from review_loop.static_checks import check_static_invariants


VALID_MODELS = frozenset({"inherit", "flash_lite", "flash", "pro"})
TRAJECTORY_HISTORY_LIMIT = 5

type _LogFn = Callable[..., None]
type _PhaseFn = Callable[[str], None]
type _AgentFn = Callable[..., Awaitable[Mapping[str, object]]]
type _TrajectoryFn = Callable[..., Awaitable[Sequence[Mapping[str, object]]]]


@dataclasses.dataclass(frozen=True)
class ReviewTask:
  """Typed Stage-1 parallel agent execution descriptor for tactical and macro tasks."""

  task_id: str
  role_title: str
  prompt: str
  schema: Mapping[str, object]
  model: str


type _ParallelFn = Callable[
  [Sequence[ReviewTask], Callable[[ReviewTask], Awaitable[Mapping[str, object]]]],
  Awaitable[list[Mapping[str, object]]],
]


async def run_review(runtime: Mapping[str, object], repo_root: Path = DEFAULT_REPO_ROOT) -> None:
  """Run the Stage-0 Digest, Stage-1 Parallel Dual-Mode Reviews, and conditional Stage-2 Arbiter."""
  log = cast("_LogFn", runtime["log"])
  phase = cast("_PhaseFn", runtime["phase"])
  agent = cast("_AgentFn", runtime["agent"])
  parallel = cast("_ParallelFn", runtime["parallel"])
  args = _parse_args(runtime.get("args"))

  phase("Collect Diff, Structural Digest, & Static Checks")
  diff_bundle = collect_changes(args.base_ref, repo_root=repo_root)
  static_issues = check_static_invariants(
    repo_root=repo_root, check_branch=diff_bundle.targets_worktree
  )
  if not diff_bundle.inline_diff and not diff_bundle.omitted_files:
    _write_empty_report(diff_bundle, static_issues)
    return

  incremental_head = bool(args.prior_fixes) and args.base_ref == "HEAD"
  prior_snap = await _recover_prior_digest(
    runtime, args, diff_bundle.base_rev, incremental_head=incremental_head
  )
  digest = build_structural_digest(
    diff_bundle,
    repo_root=repo_root,
    prior_snapshot=prior_snap,
    incremental_head=incremental_head,
  )
  scope = resolve_review_scope(
    args.raw_scope,
    base_ref=args.base_ref,
    model=args.model,
    prior_fixes=args.prior_fixes,
    has_branch_commits=has_commits_ahead_of_default(repo_root),
  )
  macro_active = should_run_macro_critic(
    diff_bundle,
    digest,
    scope=scope,
    prior_fixes=args.prior_fixes,
    repo_root=repo_root,
  )
  log(
    f"Base={args.base_ref}, scope={scope}, model={args.model}, "
    f"macro={macro_active}({args.macro_model}), "
    f"touched_files={len(diff_bundle.changed_files)}, "
    f"omitted_files={len(diff_bundle.omitted_files)}, "
    f"commits={len(diff_bundle.commit_subjects)}, static_issues={len(static_issues)}"
  )

  tasks, tactical_specs, active_lens_ids = _build_stage1_tasks(
    args, diff_bundle, digest, repo_root=repo_root, macro_active=macro_active
  )

  phase("Parallel Fresh-Context Reviews")
  results = await parallel(
    tasks,
    lambda task: agent(
      task.prompt, schema=task.schema, role=task.role_title, type_name="research", model=task.model
    ),
  )

  phase("Aggregate & Arbitrate Findings")
  tactical_results = results[: len(tactical_specs)]
  auto_fix, needs_decision = aggregate_findings(
    tactical_specs, tactical_results, repo_root=repo_root
  )
  macro_challenges = _extract_macro_challenges(results[-1]) if macro_active else []
  stage1 = Stage1Candidates(
    auto_fix=auto_fix, needs_decision=needs_decision, macro_challenges=macro_challenges
  )

  arbiter_ran = False
  vetoed_count = 0
  review_map = digest.review_map
  if should_run_arbiter(stage1, macro_active=macro_active):
    arbiter_ran = True
    arbiter_model = args.model if scope == "step" else args.macro_model
    arb_prompt = build_arbiter_prompt(
      index_stage1_candidates(stage1),
      digest,
      user_goal=args.user_goal,
      approved_decisions=args.approved_decisions,
    )
    arb_raw = await agent(
      arb_prompt,
      schema=ARBITER_SCHEMA,
      role=ARBITER_ROLE_TITLE,
      type_name="research",
      model=arbiter_model,
    )
    outcome = apply_arbitration(
      stage1, arb_raw, base_review_map=digest.review_map, repo_root=repo_root
    )
    auto_fix, needs_decision, review_map, vetoed_count = (
      outcome.auto_fix,
      outcome.needs_decision,
      outcome.review_map,
      outcome.vetoed_count,
    )

  status = "action_required" if (static_issues or auto_fix or needs_decision) else "clean"
  log(
    f"Review complete: status={status}, lenses={active_lens_ids}, arbiter={arbiter_ran}, "
    f"vetoed={vetoed_count}, auto_fix={len(auto_fix)}, needs_decision={len(needs_decision)}"
  )
  raw_map_notes = review_map.get("architectural_notes")
  persisted_notes = (
    tuple(str(n).strip() for n in cast("Sequence[object]", raw_map_notes) if str(n).strip())
    if isinstance(raw_map_notes, Sequence) and not isinstance(raw_map_notes, (str, bytes))
    else ()
  )
  snapshot_out = dataclasses.replace(digest.snapshot, architectural_notes=persisted_notes)
  _write_report(
    {
      "status": status,
      "active_lenses": active_lens_ids,
      "macro_active": macro_active,
      "arbiter_ran": arbiter_ran,
      "vetoed_count": vetoed_count,
      "touched_files": diff_bundle.changed_files,
      "omitted_files": diff_bundle.omitted_files,
      "static_issues": static_issues,
      "auto_fix": auto_fix,
      "needs_decision": needs_decision,
      "review_map": review_map,
      "digest_snapshot": snapshot_out.to_dict(),
    }
  )


@dataclasses.dataclass(frozen=True)
class _ParsedArgs:
  base_ref: str
  user_goal: str
  approved_decisions: str
  prior_fixes: str
  focus_files: list[str]
  model: str
  macro_model: str
  raw_scope: str
  prior_digest: Mapping[str, object] | None


def _parse_args(raw_args: object) -> _ParsedArgs:
  model = _read_string_arg(raw_args, "model", default="inherit")
  macro_model = _read_string_arg(raw_args, "macro_model", default="inherit")
  for label, chosen in (("model", model), ("macro_model", macro_model)):
    if chosen not in VALID_MODELS:
      msg = f"Invalid {label} '{chosen}'; expected one of {sorted(VALID_MODELS)}"
      raise ValueError(msg)
  return _ParsedArgs(
    base_ref=_read_string_arg(raw_args, "base", default="HEAD"),
    user_goal=_read_string_arg(raw_args, "user_goal"),
    approved_decisions=_read_decisions_arg(raw_args, "approved_decisions"),
    prior_fixes=_read_string_arg(raw_args, "prior_fixes"),
    focus_files=_read_string_list_arg(raw_args, "focus_files"),
    model=model,
    macro_model=macro_model,
    raw_scope=_read_string_arg(raw_args, "scope"),
    prior_digest=_read_mapping_arg(raw_args, "prior_digest"),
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


def _read_string_list_arg(raw_args: object, key: str) -> list[str]:
  if not isinstance(raw_args, Mapping):
    return []
  args_map = cast("Mapping[str, object]", raw_args)
  value = args_map.get(key)
  if isinstance(value, str):
    return [part.strip() for part in value.split(",") if part.strip()]
  if not isinstance(value, Sequence):
    return []
  items = cast("Sequence[object]", value)
  return [str(item).strip() for item in items if str(item).strip()]


def _read_decisions_arg(raw_args: object, key: str) -> str:
  if not isinstance(raw_args, Mapping):
    return ""
  args_map = cast("Mapping[str, object]", raw_args)
  value = args_map.get(key)
  if value is None:
    return ""
  if isinstance(value, Sequence) and not isinstance(value, str):
    items = [str(item).strip() for item in cast("Sequence[object]", value) if str(item).strip()]
    return "\n".join(f"- {item}" for item in items)
  return str(value).strip()


def _read_mapping_arg(raw_args: object, key: str) -> Mapping[str, object] | None:
  if not isinstance(raw_args, Mapping):
    return None
  value = cast("Mapping[str, object]", raw_args).get(key)
  if isinstance(value, str) and value.strip():
    parsed = load_json_value(value)
    return cast("Mapping[str, object]", parsed) if isinstance(parsed, Mapping) else None
  return cast("Mapping[str, object]", value) if isinstance(value, Mapping) else None


async def _recover_prior_digest(
  runtime: Mapping[str, object],
  args: _ParsedArgs,
  current_base_rev: str,
  *,
  incremental_head: bool,
) -> Mapping[str, object] | None:
  if args.prior_digest is not None or not args.prior_fixes:
    return args.prior_digest
  trajectory_obj = runtime.get("trajectory")
  if not callable(trajectory_obj):
    return None
  trajectory_fn = cast("_TrajectoryFn", trajectory_obj)
  steps = await trajectory_fn(tools=["run_workflow"], last=TRAJECTORY_HISTORY_LIMIT)
  fallback_snap: Mapping[str, object] | None = None
  for step in reversed(list(steps)):
    raw_out = step.get("output")
    if not isinstance(raw_out, str):
      continue
    snap = _extract_snapshot_from_output(raw_out)
    if snap is None:
      continue
    snap_base = str(snap.get("base_rev", "")).strip()
    if not snap_base or not current_base_rev or snap_base == current_base_rev:
      return snap
    if incremental_head and fallback_snap is None:
      fallback_snap = snap
  return fallback_snap


def _extract_snapshot_from_output(raw_output: str) -> Mapping[str, object] | None:
  if '"digest_snapshot"' not in raw_output:
    return None
  search_pos = 0
  while True:
    brace_idx = raw_output.find("{", search_pos)
    if brace_idx < 0:
      return None
    try:
      payload, _ = raw_decode_json_value(raw_output, brace_idx)
    except json.JSONDecodeError:
      search_pos = brace_idx + 1
      continue
    if isinstance(payload, Mapping):
      snap = cast("Mapping[str, object]", payload).get("digest_snapshot")
      if isinstance(snap, Mapping):
        return cast("Mapping[str, object]", snap)
    search_pos = brace_idx + 1


def _build_stage1_tasks(
  args: _ParsedArgs,
  diff_bundle: DiffBundle,
  digest: StructuralDigest,
  *,
  repo_root: Path,
  macro_active: bool,
) -> tuple[list[ReviewTask], list[LensSpec], list[str]]:
  tracked_files = [line for line in run_git(repo_root, "ls-files", "-z").split("\0") if line]
  context = ReviewContext(
    diff_bundle=diff_bundle,
    tracked_files=tracked_files,
    user_goal=args.user_goal,
    prior_fixes=args.prior_fixes,
    approved_decisions=args.approved_decisions,
    omitted_summaries=digest.omitted_summaries,
    pass2_delta_markdown=digest.pass2_delta_markdown,
  )
  routing_files = (
    args.focus_files if (args.prior_fixes and args.focus_files) else diff_bundle.changed_files
  )
  lenses = load_lens_specs(routing_files, repo_root=repo_root)
  tasks = [
    ReviewTask(
      task_id=spec.lens_id,
      role_title=spec.role_title,
      prompt=build_prompt(spec, context, repo_root=repo_root),
      schema=FINDING_SCHEMA,
      model=args.model,
    )
    for spec in lenses
  ]
  if macro_active:
    tasks.append(
      ReviewTask(
        task_id=MACRO_LENS_ID,
        role_title=MACRO_ROLE_TITLE,
        prompt=build_macro_prompt(
          digest, user_goal=args.user_goal, approved_decisions=args.approved_decisions
        ),
        schema=MACRO_SCHEMA,
        model=args.macro_model,
      )
    )
  return tasks, lenses, [t.task_id for t in tasks]


def _extract_macro_challenges(raw_result: Mapping[str, object]) -> list[Mapping[str, object]]:
  raw_list = raw_result.get("challenges")
  if not isinstance(raw_list, list):
    return []
  return [
    cast("Mapping[str, object]", item)
    for item in cast("list[object]", raw_list)
    if isinstance(item, Mapping)
  ]


def _write_empty_report(diff_bundle: DiffBundle, static_issues: list[dict[str, str]]) -> None:
  _write_report(
    {
      "status": "action_required" if static_issues else "clean",
      "active_lenses": [],
      "macro_active": False,
      "arbiter_ran": False,
      "vetoed_count": 0,
      "touched_files": diff_bundle.changed_files,
      "omitted_files": [],
      "static_issues": static_issues,
      "auto_fix": [],
      "needs_decision": [],
      "review_map": {},
      "digest_snapshot": {},
    }
  )


def _write_report(report: Mapping[str, object]) -> None:
  sys.stdout.write(f"{json.dumps(report, indent=2)}\n")
  sys.stdout.flush()
