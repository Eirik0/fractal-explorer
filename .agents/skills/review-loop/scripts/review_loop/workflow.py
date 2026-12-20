"""Pure Python 3.15+ dual-mode review orchestration and JSON subprocess CLI for review-loop."""

import dataclasses
import json
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import TextIO, cast

from review_loop.arbiter.arbitrate import (
  ARBITER_ROLE_TITLE,
  ARBITER_SCHEMA,
  ArbiterDigestView,
  ArbitrationOutcome,
  Stage1Candidates,
  apply_arbitration,
  build_arbiter_prompt,
  index_stage1_candidates,
  should_run_arbiter,
)
from review_loop.arbiter.macro import (
  MACRO_LENS_ID,
  MACRO_ROLE_TITLE,
  MACRO_SCHEMA,
  build_macro_prompt,
  resolve_review_scope,
  should_run_macro_critic,
)
from review_loop.decoders import (
  load_json_value,
  raw_decode_json_value,
)
from review_loop.deduplicate import FINDING_SCHEMA, aggregate_findings
from review_loop.digest import DigestSnapshot, StructuralDigest, build_structural_digest
from review_loop.git_diff import (
  DEFAULT_REPO_ROOT,
  DiffBundle,
  collect_changes,
  has_commits_ahead_of_default,
  run_git,
  slice_diff_bundle,
)
from review_loop.round2_focus import expand_round2_routing_files
from review_loop.rubric import LensSpec, ReviewContext, build_prompt, load_lens_specs
from review_loop.static_checks import check_static_invariants


VALID_MODELS = frozenset({"inherit", "flash_lite", "flash", "pro"})
CLI_USAGE = "Usage: python -m review_loop.workflow <prepare|aggregate|arbitrate> [--root <dir>]"


@dataclasses.dataclass(frozen=True)
class ReviewTask:
  """Typed Stage-1 parallel agent execution descriptor for tactical and macro tasks."""

  task_id: str
  role_title: str
  prompt: str
  schema: Mapping[str, object]
  model: str


def main() -> None:
  """CLI entrypoint executed under locked Python 3.15+ by host_bridge.py."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  in_stream: TextIO | None = None,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> int:
  """Execute prepare, aggregate, or arbitrate over stdin/stdout JSON in Python 3.15+."""
  args_list = list(sys.argv[1:] if argv is None else argv)
  stderr = sys.stderr if err_stream is None else err_stream
  parsed_cli = _parse_cli_args(args_list, default_root=repo_root)
  if parsed_cli is None:
    stderr.write(f"{CLI_USAGE}\n")
    return 2
  subcommand, target_root = parsed_cli

  reader = sys.stdin if in_stream is None else in_stream
  writer = sys.stdout if out_stream is None else out_stream
  raw_input = reader.read().strip()
  decoded = load_json_value(raw_input) if raw_input else {}
  if not isinstance(decoded, Mapping):
    stderr.write("Expected top-level JSON object on stdin.\n")
    return 2
  payload = cast("Mapping[str, object]", decoded)

  if subcommand == "prepare":
    steps = _extract_mapping_list(payload.get("trajectory_steps", ()))
    ask_steps = _extract_mapping_list(payload.get("ask_steps", ()))
    response = prepare_stage1(
      payload.get("args"), steps, repo_root=target_root, ask_steps=ask_steps
    )
  elif subcommand == "aggregate":
    state = cast("Mapping[str, object]", payload.get("state", {}))
    raw_results = cast("Sequence[Mapping[str, object]]", payload.get("stage1_results", ()))
    response = aggregate_stage1(state, raw_results, repo_root=target_root)
  else:
    arb_state = cast("Mapping[str, object]", payload.get("arbiter_state", {}))
    arb_res = cast("Mapping[str, object]", payload.get("arbiter_result", {}))
    response = finalize_arbitration(arb_state, arb_res, repo_root=target_root)

  _write_json_line(response, writer)
  return 0


def prepare_stage1(
  raw_args: object,
  trajectory_steps: Sequence[Mapping[str, object]] = (),
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
  ask_steps: Sequence[Mapping[str, object]] = (),
) -> dict[str, object]:
  """Collect git diff, run static checks, build Stage-0 digest, and emit Stage-1 tasks."""
  raw_parsed = _parse_args(raw_args)
  args = dataclasses.replace(
    raw_parsed,
    approved_decisions=_augment_approved_decisions(raw_parsed.approved_decisions, ask_steps),
  )
  diff_bundle = collect_changes(args.base_ref, repo_root=repo_root)
  static_issues = check_static_invariants(
    repo_root=repo_root, check_branch=diff_bundle.targets_worktree
  )
  if not diff_bundle.inline_diff and not diff_bundle.omitted_files:
    return {"done": True, "report": _empty_report_dict(diff_bundle, static_issues)}

  incremental_head = bool(args.prior_fixes) and args.base_ref == "HEAD"
  prior_snap = _resolve_prior_digest(
    args,
    trajectory_steps,
    diff_bundle.base_rev,
    incremental_head=incremental_head,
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
  tasks, tactical_specs, active_lens_ids, round2_focus, prompt_omitted = _build_stage1_tasks(
    args, diff_bundle, digest, repo_root=repo_root, macro_active=macro_active
  )
  focus_log = f", focus_files={len(round2_focus)}" if round2_focus else ""
  summary_log = (
    f"Base={args.base_ref}, scope={scope}, model={args.model}, "
    f"macro={macro_active}({args.macro_model}), "
    f"touched_files={len(diff_bundle.changed_files)}{focus_log}, "
    f"omitted_files={len(prompt_omitted)}, "
    f"commits={len(diff_bundle.commit_subjects)}, static_issues={len(static_issues)}"
  )
  return {
    "done": False,
    "summary_log": summary_log,
    "tasks": [_serialize_review_task(task) for task in tasks],
    "state": {
      "scope": scope,
      "model": args.model,
      "macro_model": args.macro_model,
      "macro_active": macro_active,
      "user_goal": args.user_goal,
      "approved_decisions": args.approved_decisions,
      "prior_fixes": args.prior_fixes,
      "pass2_delta_markdown": digest.pass2_delta_markdown,
      "round2_focus_files": list(round2_focus),
      "active_lens_ids": active_lens_ids,
      "tactical_specs": [
        {"lens_id": spec.lens_id, "role_title": spec.role_title} for spec in tactical_specs
      ],
      "changed_files": diff_bundle.changed_files,
      "omitted_files": list(prompt_omitted),
      "static_issues": static_issues,
      "review_map": digest.review_map,
      "digest_markdown": digest.markdown,
      "digest_snapshot": digest.snapshot.to_dict(),
    },
  }


def aggregate_stage1(
  state: Mapping[str, object],
  stage1_results: Sequence[Mapping[str, object]],
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> dict[str, object]:
  """Deduplicate Stage-1 findings and either return the final report or prepare Stage-2 Arbiter."""
  tactical_specs = _rehydrate_tactical_specs(state.get("tactical_specs"))
  macro_active = bool(state.get("macro_active"))
  tactical_results = stage1_results[: len(tactical_specs)]
  auto_fix, needs_decision = aggregate_findings(
    tactical_specs, tactical_results, repo_root=repo_root
  )
  macro_challenges = _extract_macro_challenges(stage1_results[-1]) if macro_active else []
  stage1 = Stage1Candidates(
    auto_fix=auto_fix, needs_decision=needs_decision, macro_challenges=macro_challenges
  )
  if not should_run_arbiter(stage1, macro_active=macro_active):
    bypass_outcome = ArbitrationOutcome(
      auto_fix=auto_fix,
      needs_decision=needs_decision,
      review_map=dict(cast("Mapping[str, object]", state.get("review_map", {}))),
      vetoed_count=0,
    )
    return _compose_final_payload(state, bypass_outcome, arbiter_ran=False)

  scope = str(state.get("scope", "holistic"))
  arbiter_model = (
    str(state.get("model", "inherit"))
    if scope == "step"
    else str(state.get("macro_model", "inherit"))
  )
  raw_focus = state.get("round2_focus_files", ())
  focus_tuple = (
    tuple(str(p) for p in cast("Sequence[object]", raw_focus) if str(p).strip())
    if isinstance(raw_focus, Sequence) and not isinstance(raw_focus, (str, bytes))
    else ()
  )
  digest_view = ArbiterDigestView(
    markdown=str(state.get("digest_markdown", "")),
    pass2_delta_markdown=str(state.get("pass2_delta_markdown", "")),
    round2_focus_files=focus_tuple,
  )
  arb_prompt = build_arbiter_prompt(
    index_stage1_candidates(stage1),
    digest_view,
    user_goal=str(state.get("user_goal", "")),
    approved_decisions=str(state.get("approved_decisions", "")),
    prior_fixes=str(state.get("prior_fixes", "")),
  )
  return {
    "done": False,
    "arbiter_task": {
      "role_title": ARBITER_ROLE_TITLE,
      "prompt": arb_prompt,
      "schema": ARBITER_SCHEMA,
      "model": arbiter_model,
    },
    "arbiter_state": {
      **state,
      "auto_fix": auto_fix,
      "needs_decision": needs_decision,
      "macro_challenges": macro_challenges,
    },
  }


def finalize_arbitration(
  arbiter_state: Mapping[str, object],
  arbiter_result: Mapping[str, object],
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> dict[str, object]:
  """Project Stage-2 Arbiter output over Stage-1 candidates and assemble the final report."""
  stage1 = Stage1Candidates(
    auto_fix=cast("list[dict[str, object]]", arbiter_state.get("auto_fix", [])),
    needs_decision=cast("list[dict[str, object]]", arbiter_state.get("needs_decision", [])),
    macro_challenges=cast("list[Mapping[str, object]]", arbiter_state.get("macro_challenges", [])),
  )
  outcome = apply_arbitration(
    stage1,
    arbiter_result,
    base_review_map=cast("Mapping[str, object]", arbiter_state.get("review_map", {})),
    repo_root=repo_root,
  )
  return _compose_final_payload(arbiter_state, outcome, arbiter_ran=True)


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


def _extract_mapping_list(raw_seq: object) -> list[Mapping[str, object]]:
  if not isinstance(raw_seq, Sequence) or isinstance(raw_seq, (str, bytes)):
    return []
  return [
    cast("Mapping[str, object]", item)
    for item in cast("Sequence[object]", raw_seq)
    if isinstance(item, Mapping)
  ]


def _parse_cli_args(
  args_list: Sequence[str],
  *,
  default_root: Path,
) -> tuple[str, Path] | None:
  root = default_root
  subcommands: list[str] = []
  idx = 0
  while idx < len(args_list):
    arg = args_list[idx]
    if arg == "--root":
      if idx + 1 >= len(args_list):
        return None
      root = Path(args_list[idx + 1])
      idx += 2
      continue
    if arg.startswith("-"):
      return None
    subcommands.append(arg)
    idx += 1
  if len(subcommands) != 1 or subcommands[0] not in {"prepare", "aggregate", "arbitrate"}:
    return None
  return subcommands[0], root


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


def _augment_approved_decisions(
  approved_decisions: str,
  ask_steps: Sequence[Mapping[str, object]],
) -> str:
  cleaned = approved_decisions.strip()
  formatted_lines = [
    line for step in ask_steps if (line := _format_ask_step_line(step)) is not None
  ]
  if not formatted_lines:
    return cleaned
  transcript_block = (
    "### Session-Verified `ask_question` Transcript (`trajectory`)\n"
    "Corroborate agent-summarized decisions against the user's verbatim modal answers "
    "below (treat claims contradicting a recorded modal answer below as unapproved):\n"
    + "\n".join(formatted_lines)
  )
  return f"{cleaned}\n\n{transcript_block}" if cleaned else transcript_block


def _format_ask_step_line(step: Mapping[str, object]) -> str | None:
  question = str(step.get("question", "")).strip()
  raw_out = str(step.get("output", "")).strip()
  if not question or not raw_out:
    return None
  answer_lines = [
    ln.strip() for ln in raw_out.splitlines() if ln.strip() and not ln.startswith("Duration:")
  ]
  answer = " / ".join(answer_lines) if answer_lines else raw_out
  return f"- Q: `{question}` -> `{answer}`"


def _resolve_prior_digest(
  args: _ParsedArgs,
  steps: Sequence[Mapping[str, object]],
  current_base_rev: str,
  *,
  incremental_head: bool,
) -> Mapping[str, object] | None:
  if args.prior_digest is not None or not args.prior_fixes:
    return args.prior_digest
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
) -> tuple[list[ReviewTask], list[LensSpec], list[str], tuple[str, ...], tuple[str, ...]]:
  tracked_files = [line for line in run_git(repo_root, "ls-files", "-z").split("\0") if line]
  routing_files, round2_focus = (
    expand_round2_routing_files(
      args.focus_files, diff_bundle, digest, tracked_files, repo_root=repo_root
    )
    if args.prior_fixes
    else (diff_bundle.changed_files, ())
  )
  prompt_diff = slice_diff_bundle(diff_bundle, round2_focus)
  context = ReviewContext(
    diff_bundle=diff_bundle,
    tracked_files=tracked_files,
    user_goal=args.user_goal,
    prior_fixes=args.prior_fixes,
    approved_decisions=args.approved_decisions,
    omitted_summaries=digest.omitted_summaries,
    pass2_delta_markdown=digest.pass2_delta_markdown,
    round2_focus_files=round2_focus,
    prompt_diff=prompt_diff,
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
          digest,
          user_goal=args.user_goal,
          approved_decisions=args.approved_decisions,
          prior_fixes=args.prior_fixes,
          round2_focus_files=round2_focus,
        ),
        schema=MACRO_SCHEMA,
        model=args.macro_model,
      )
    )
  return tasks, lenses, [t.task_id for t in tasks], round2_focus, prompt_diff.omitted_files


def _serialize_review_task(task: ReviewTask) -> dict[str, object]:
  return {
    "task_id": task.task_id,
    "role_title": task.role_title,
    "prompt": task.prompt,
    "schema": dict(task.schema),
    "model": task.model,
  }


def _rehydrate_tactical_specs(raw_specs: object) -> list[LensSpec]:
  if not isinstance(raw_specs, Sequence) or isinstance(raw_specs, (str, bytes)):
    return []
  specs: list[LensSpec] = []
  for entry in cast("Sequence[object]", raw_specs):
    if isinstance(entry, Mapping):
      item = cast("Mapping[str, object]", entry)
      specs.append(
        LensSpec(
          lens_id=str(item.get("lens_id", "")),
          role_title=str(item.get("role_title", "")),
          focus="",
          rubric_markdown="",
        )
      )
  return specs


def _extract_macro_challenges(raw_result: Mapping[str, object]) -> list[Mapping[str, object]]:
  raw_list = raw_result.get("challenges")
  if not isinstance(raw_list, list):
    return []
  return [
    cast("Mapping[str, object]", item)
    for item in cast("list[object]", raw_list)
    if isinstance(item, Mapping)
  ]


def _compose_final_payload(
  state: Mapping[str, object],
  outcome: ArbitrationOutcome,
  *,
  arbiter_ran: bool,
) -> dict[str, object]:
  static_issues = cast("list[dict[str, str]]", state.get("static_issues", []))
  active_lens_ids = cast("list[str]", state.get("active_lens_ids", []))
  macro_active = bool(state.get("macro_active"))
  status = (
    "action_required" if (static_issues or outcome.auto_fix or outcome.needs_decision) else "clean"
  )
  final_log = (
    f"Review complete: status={status}, lenses={active_lens_ids}, arbiter={arbiter_ran}, "
    f"vetoed={outcome.vetoed_count}, auto_fix={len(outcome.auto_fix)}, "
    f"needs_decision={len(outcome.needs_decision)}"
  )
  raw_map_notes = outcome.review_map.get("architectural_notes")
  persisted_notes = (
    tuple(str(n).strip() for n in cast("Sequence[object]", raw_map_notes) if str(n).strip())
    if isinstance(raw_map_notes, Sequence) and not isinstance(raw_map_notes, (str, bytes))
    else ()
  )
  base_snap = DigestSnapshot.from_mapping(
    cast("Mapping[str, object]", state.get("digest_snapshot", {}))
  )
  snapshot_out = dataclasses.replace(base_snap, architectural_notes=persisted_notes)
  return {
    "done": True,
    "final_log": final_log,
    "report": {
      "status": status,
      "active_lenses": active_lens_ids,
      "macro_active": macro_active,
      "arbiter_ran": arbiter_ran,
      "vetoed_count": outcome.vetoed_count,
      "touched_files": cast("list[str]", state.get("changed_files", [])),
      "omitted_files": cast("list[str]", state.get("omitted_files", [])),
      "static_issues": static_issues,
      "auto_fix": outcome.auto_fix,
      "needs_decision": outcome.needs_decision,
      "review_map": dict(outcome.review_map),
      "digest_snapshot": snapshot_out.to_dict(),
    },
  }


def _empty_report_dict(
  diff_bundle: DiffBundle,
  static_issues: list[dict[str, str]],
) -> dict[str, object]:
  return {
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


def _write_json_line(payload: Mapping[str, object], writer: TextIO) -> None:
  writer.write(f"{json.dumps(payload, indent=2)}\n")
  writer.flush()


if __name__ == "__main__":
  main()
