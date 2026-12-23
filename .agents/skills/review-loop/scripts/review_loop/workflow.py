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
from review_loop.decoders import load_json_value
from review_loop.deduplicate import FINDING_SCHEMA, aggregate_findings
from review_loop.digest import DigestSnapshot, StructuralDigest, build_structural_digest
from review_loop.git_diff import (
  DEFAULT_REPO_ROOT,
  DiffBundle,
  collect_changes,
  has_commits_ahead_of_default,
  run_git,
)
from review_loop.pass1_cache import (
  PASS1_CACHE_PATH,
  Pass2Resolution,
  extract_clean_strings,
  maybe_short_circuit_round2,
  persist_pass1_cache,
  refresh_pass1_cache_after_arbiter,
  resolve_pass2_inputs,
)
from review_loop.rubric import LensSpec, ReviewContext, build_prompt, load_lens_specs


VALID_MODELS = frozenset({"inherit", "flash_lite", "flash", "pro"})
CLI_USAGE = "Usage: python -m review_loop.workflow <prepare|aggregate|arbitrate> [--root <dir>]"
MIN_ANSWER_PREFIX_LEN = 2

__all__ = [
  "PASS1_CACHE_PATH",
  "ReviewTask",
  "aggregate_stage1",
  "finalize_arbitration",
  "main",
  "prepare_stage1",
  "run_cli",
]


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
  error_stream: TextIO | None = None,
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> int:
  """Execute prepare, aggregate, or arbitrate over stdin/stdout JSON in Python 3.15+."""
  args_list = list(sys.argv[1:] if argv is None else argv)
  stderr = sys.stderr if error_stream is None else error_stream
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
    ask_steps = _extract_mapping_list(payload.get("ask_steps", ()))
    response = prepare_stage1(payload.get("args"), repo_root=target_root, ask_steps=ask_steps)
  elif subcommand == "aggregate":
    state = cast("Mapping[str, object]", payload.get("state", {}))
    raw_results = cast("Sequence[Mapping[str, object]]", payload.get("stage1_results", ()))
    response = aggregate_stage1(state, raw_results, repo_root=target_root)
  else:
    arbiter_state = cast("Mapping[str, object]", payload.get("arbiter_state", {}))
    arbiter_result = cast("Mapping[str, object]", payload.get("arbiter_result", {}))
    response = finalize_arbitration(arbiter_state, arbiter_result, repo_root=target_root)

  _write_json_line(response, writer)
  return 0


def prepare_stage1(
  raw_args: object,
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
  ask_steps: Sequence[Mapping[str, object]] = (),
) -> dict[str, object]:
  """Collect git diff, resolve Pass-1 cache, build Stage-0 digest, and emit Stage-1 tasks."""
  raw_parsed = _parse_args(raw_args)
  args = dataclasses.replace(
    raw_parsed,
    approved_decisions=_augment_approved_decisions(raw_parsed.approved_decisions, ask_steps),
  )
  full_bundle = collect_changes(args.base_ref, repo_root=repo_root)
  if not full_bundle.inline_diff and not full_bundle.omitted_files:
    return {"done": True, "report": _empty_report_dict(full_bundle)}

  pass2 = resolve_pass2_inputs(
    full_bundle,
    prior_fixes=args.prior_fixes,
    prior_digest=args.prior_digest,
    repo_root=repo_root,
  )
  incremental_head = bool(args.prior_fixes) and args.base_ref == "HEAD"
  digest = build_structural_digest(
    full_bundle,
    repo_root=repo_root,
    prior_snapshot=pass2.prior_snapshot,
    incremental_head=incremental_head,
  )
  if pass2.exact_delta:
    short_circuit = maybe_short_circuit_round2(
      pass2.review_bundle,
      digest,
      force_round2=args.force_round2,
      repo_root=repo_root,
    )
    if short_circuit is not None:
      return {"done": True, "report": short_circuit}

  pass1_cache_meta = (
    persist_pass1_cache(repo_root, full_bundle, digest)
    if not args.prior_fixes and full_bundle.targets_worktree and full_bundle.base_rev
    else None
  )
  scope = resolve_review_scope(
    args.raw_scope,
    base_ref=args.base_ref,
    model=args.model,
    prior_fixes=args.prior_fixes,
    has_branch_commits=has_commits_ahead_of_default(repo_root),
  )
  macro_active = should_run_macro_critic(
    full_bundle,
    digest,
    scope=scope,
    prior_fixes=args.prior_fixes,
    repo_root=repo_root,
  )
  tasks, tactical_specs, active_lens_ids = _build_stage1_tasks(
    args, pass2, digest, repo_root=repo_root, macro_active=macro_active
  )
  review_bundle = pass2.review_bundle
  delta_log = (
    f", pass2_delta={'exact' if pass2.exact_delta else 'fallback'}" if args.prior_fixes else ""
  )
  summary_log = (
    f"Base={args.base_ref}, scope={scope}, model={args.model}, "
    f"macro={macro_active}({args.macro_model}){delta_log}, "
    f"touched_files={len(review_bundle.changed_files)}, "
    f"omitted_files={len(review_bundle.omitted_files)}, "
    f"commits={len(full_bundle.commit_subjects)}"
  )
  state: dict[str, object] = {
    "scope": scope,
    "model": args.model,
    "macro_model": args.macro_model,
    "macro_active": macro_active,
    "user_goal": args.user_goal,
    "approved_decisions": args.approved_decisions,
    "prior_fixes": args.prior_fixes,
    "pass2_delta_markdown": digest.pass2_delta_markdown,
    "active_lens_ids": active_lens_ids,
    "tactical_specs": [
      {"lens_id": spec.lens_id, "role_title": spec.role_title} for spec in tactical_specs
    ],
    "changed_files": review_bundle.changed_files,
    "omitted_files": review_bundle.omitted_files,
    "review_map": digest.review_map,
    "digest_markdown": digest.markdown,
    "digest_snapshot": digest.snapshot.to_dict(),
  }
  if pass1_cache_meta is not None:
    state["pass1_cache_meta"] = pass1_cache_meta
  return {
    "done": False,
    "summary_log": summary_log,
    "tasks": [_serialize_review_task(task) for task in tasks],
    "state": state,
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
  digest_view = ArbiterDigestView(
    markdown=str(state.get("digest_markdown", "")),
    pass2_delta_markdown=str(state.get("pass2_delta_markdown", "")),
  )
  arbiter_prompt = build_arbiter_prompt(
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
      "prompt": arbiter_prompt,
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
  """Project Stage-2 Arbiter output over Stage-1 candidates and persist enriched Pass-1 notes."""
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
  final_payload = _compose_final_payload(arbiter_state, outcome, arbiter_ran=True)
  refresh_pass1_cache_after_arbiter(repo_root, arbiter_state, final_payload)
  return final_payload


@dataclasses.dataclass(frozen=True)
class _ParsedArgs:
  base_ref: str
  user_goal: str
  approved_decisions: str
  prior_fixes: str
  force_round2: bool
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
  i = 0
  while i < len(args_list):
    arg = args_list[i]
    if arg == "--root":
      if i + 1 >= len(args_list):
        return None
      root = Path(args_list[i + 1])
      i += 2
      continue
    if arg.startswith("-"):
      return None
    subcommands.append(arg)
    i += 1
  if len(subcommands) != 1 or subcommands[0] not in {"prepare", "aggregate", "arbitrate"}:
    return None
  return subcommands[0], root


def _parse_args(raw_args: object) -> _ParsedArgs:
  model = _read_string_arg(raw_args, "model", default="inherit")
  macro_model = _read_string_arg(raw_args, "macro_model", default="inherit")
  for label, chosen in (("model", model), ("macro_model", macro_model)):
    if chosen not in VALID_MODELS:
      message = f"Invalid {label} '{chosen}'; expected one of {sorted(VALID_MODELS)}"
      raise ValueError(message)
  return _ParsedArgs(
    base_ref=_read_string_arg(raw_args, "base", default="HEAD"),
    user_goal=_read_string_arg(raw_args, "user_goal"),
    approved_decisions=_read_decisions_arg(raw_args, "approved_decisions"),
    prior_fixes=_read_string_arg(raw_args, "prior_fixes"),
    force_round2=_read_bool_arg(raw_args, "force_round2"),
    model=model,
    macro_model=macro_model,
    raw_scope=_read_string_arg(raw_args, "scope"),
    prior_digest=_read_mapping_arg(raw_args, "prior_digest"),
  )


def _read_string_arg(raw_args: object, key: str, default: str = "") -> str:
  if not isinstance(raw_args, Mapping):
    return default
  value = cast("Mapping[str, object]", raw_args).get(key)
  if value is None:
    return default
  text = str(value).strip()
  return text or default


def _read_bool_arg(raw_args: object, key: str) -> bool:
  if not isinstance(raw_args, Mapping):
    return False
  value = cast("Mapping[str, object]", raw_args).get(key)
  if isinstance(value, bool):
    return value
  return isinstance(value, str) and value.strip().lower() == "true"


def _read_decisions_arg(raw_args: object, key: str) -> str:
  if not isinstance(raw_args, Mapping):
    return ""
  value = cast("Mapping[str, object]", raw_args).get(key)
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
  question = " ".join(str(step.get("question", "")).split())
  raw_out = str(step.get("output", "")).strip()
  if not question or not raw_out:
    return None
  cleaned_lines: list[str] = []
  for raw_line in raw_out.splitlines():
    stripped = raw_line.strip()
    if not stripped or stripped.lower().startswith("duration:"):
      continue
    cleaned = _strip_answer_prefix(stripped)
    if cleaned:
      cleaned_lines.append(cleaned)
  answer = " ".join((" / ".join(cleaned_lines) if cleaned_lines else raw_out).split())
  return f"- Q: {question} -> A: {answer}"


def _strip_answer_prefix(line: str) -> str:
  head, separator, tail = line.partition(":")
  if (
    separator
    and len(head) >= MIN_ANSWER_PREFIX_LEN
    and head[0] in {"A", "a"}
    and head[1:].isdigit()
  ):
    return tail.strip()
  return line


def _build_stage1_tasks(
  args: _ParsedArgs,
  pass2: Pass2Resolution,
  digest: StructuralDigest,
  *,
  repo_root: Path,
  macro_active: bool,
) -> tuple[list[ReviewTask], list[LensSpec], list[str]]:
  tracked_files = [line for line in run_git(repo_root, "ls-files", "-z").split("\0") if line]
  review_bundle = pass2.review_bundle
  context = ReviewContext(
    diff_bundle=review_bundle,
    tracked_files=tracked_files,
    user_goal=args.user_goal,
    prior_fixes=args.prior_fixes,
    approved_decisions=args.approved_decisions,
    omitted_summaries=digest.omitted_summaries,
    pass2_delta_markdown=digest.pass2_delta_markdown,
    is_pass2_exact_delta=pass2.exact_delta,
  )
  reviewable_paths = [chunk.path for chunk in review_bundle.file_chunks]
  lenses = load_lens_specs(reviewable_paths, repo_root=repo_root)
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
        ),
        schema=MACRO_SCHEMA,
        model=args.macro_model,
      )
    )
  return tasks, lenses, [t.task_id for t in tasks]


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
  active_lens_ids = cast("list[str]", state.get("active_lens_ids", []))
  macro_active = bool(state.get("macro_active"))
  status = "action_required" if (outcome.auto_fix or outcome.needs_decision) else "clean"
  final_log = (
    f"Review complete: status={status}, lenses={active_lens_ids}, arbiter={arbiter_ran}, "
    f"vetoed={outcome.vetoed_count}, auto_fix={len(outcome.auto_fix)}, "
    f"needs_decision={len(outcome.needs_decision)}"
  )
  persisted_notes = extract_clean_strings(outcome.review_map.get("architectural_notes"))
  base_snapshot = DigestSnapshot.from_mapping(
    cast("Mapping[str, object]", state.get("digest_snapshot", {}))
  )
  snapshot_out = dataclasses.replace(base_snapshot, architectural_notes=persisted_notes)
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
      "auto_fix": outcome.auto_fix,
      "needs_decision": outcome.needs_decision,
      "review_map": dict(outcome.review_map),
      "digest_snapshot": snapshot_out.to_dict(),
    },
  }


def _empty_report_dict(diff_bundle: DiffBundle) -> dict[str, object]:
  return {
    "status": "clean",
    "active_lenses": [],
    "macro_active": False,
    "arbiter_ran": False,
    "vetoed_count": 0,
    "touched_files": diff_bundle.changed_files,
    "omitted_files": [],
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
