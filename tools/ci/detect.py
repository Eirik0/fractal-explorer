"""Evaluate changed files against project.toml Target-DAG and .github/ci.toml."""

import dataclasses
import functools
import os
import sys
from collections.abc import Sequence
from pathlib import Path, PurePosixPath
from typing import TextIO

from tools.ci import git_cli
from tools.ci.config import (
  DEFAULT_CONFIG_PATH,
  REPO_ROOT,
  CiConfig,
  JobSpec,
  TargetNode,
  expand_job_legs,
  load_config,
)


MAX_TRIGGER_PREVIEW = 2
USAGE = "Usage: python -m tools.ci.detect"


@dataclasses.dataclass(frozen=True)
class JobDecision:
  """Scheduling decision and matched file triggers for a single logical CI job."""

  job: JobSpec
  run: bool
  matched_files: tuple[str, ...]
  matrix_run: bool = False


@dataclasses.dataclass(frozen=True)
class DetectionPlan:
  """Full change-detection evaluation across all configured CI jobs."""

  unconditional_reason: str | None
  changed_files: tuple[str, ...]
  decisions: tuple[JobDecision, ...]


def main() -> None:
  """CLI entrypoint executed by determine-which-jobs in GitHub Actions."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Evaluate PR changes, write GitHub outputs and summary, and return 0/1/2 exit code."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  raw_args = sys.argv[1:] if argv is None else argv
  if raw_args:
    stderr.write(f"{USAGE}\n")
    return 2

  event_name = os.environ.get("GITHUB_EVENT_NAME", "workflow_dispatch")
  base_ref = os.environ.get("GITHUB_BASE_REF", "main")
  dispatch_scope = os.environ.get("CI_DISPATCH_SCOPE", "").strip() or "all"
  try:
    config = load_config(DEFAULT_CONFIG_PATH, REPO_ROOT)
    changed = collect_pr_changed_files(REPO_ROOT, base_ref) if event_name == "pull_request" else ()
    plan = evaluate_changes(config, event_name, changed, dispatch_scope=dispatch_scope)
    _write_github_outputs_and_summary(config, plan, stdout)
  except (OSError, RuntimeError, ValueError) as err:
    stderr.write(f"CI change detection failed: {err}\n")
    return 1
  return 0


def collect_pr_changed_files(repo_root: Path, base_ref: str) -> tuple[str, ...]:
  """Return sorted POSIX paths changed between origin/<base_ref> and HEAD."""
  if not base_ref or base_ref.startswith("-") or not _is_safe_ref(base_ref):
    msg = f"Invalid GITHUB_BASE_REF '{base_ref}'"
    raise ValueError(msg)
  raw = git_cli.git_check_output(
    repo_root,
    "diff",
    "--name-only",
    "--no-renames",
    "-z",
    "--end-of-options",
    f"origin/{base_ref}...HEAD",
  )
  paths = sorted({entry for entry in raw.split("\0") if entry})
  return tuple(paths)


def evaluate_changes(
  config: CiConfig,
  event_name: str,
  changed_files: tuple[str, ...],
  *,
  dispatch_scope: str = "all",
) -> DetectionPlan:
  """Determine which CI jobs must run using Target-DAG reverse dependencies and producer closure."""
  if event_name != "pull_request":
    return _evaluate_dispatch_plan(config, event_name, changed_files, dispatch_scope)

  infra_matches = _match_files(config.always_trigger_paths, changed_files)
  if infra_matches:
    preview = _format_file_list(infra_matches)
    reason = f"CI infrastructure changed ({preview}); running all PR jobs."
    decisions = tuple(
      JobDecision(
        job=job,
        run=not job.dispatch_only,
        matched_files=() if job.dispatch_only else infra_matches,
        matrix_run=job.os_matrix and not job.dispatch_only,
      )
      for job in config.jobs
    )
    return DetectionPlan(reason, changed_files, decisions)

  target_state = _compute_target_dirty_state(config.targets, changed_files)
  owned = {path for files in target_state.direct_files.values() for path in files}
  unowned = tuple(path for path in changed_files if path not in owned)
  if unowned:
    preview = _format_file_list(unowned)
    reason = f"Unowned paths outside `[[targets]]` ({preview}); running all PR jobs."
    decisions = tuple(
      JobDecision(
        job=job,
        run=not job.dispatch_only,
        matched_files=() if job.dispatch_only else unowned,
        matrix_run=job.os_matrix and not job.dispatch_only,
      )
      for job in config.jobs
    )
    return DetectionPlan(reason, changed_files, decisions)

  matched_by_job = {
    job.id: () if job.dispatch_only else _evaluate_job_triggers(job, target_state, changed_files)
    for job in config.jobs
  }
  matrix_by_job = {job.id: job.os_matrix and bool(matched_by_job[job.id]) for job in config.jobs}
  _apply_producer_closure(config.jobs, matched_by_job, matrix_by_job)

  decisions = tuple(
    JobDecision(
      job=job,
      run=bool(matched_by_job[job.id]),
      matched_files=matched_by_job[job.id],
      matrix_run=matrix_by_job[job.id],
    )
    for job in config.jobs
  )
  return DetectionPlan(None, changed_files, decisions)


def render_detection_summary(plan: DetectionPlan) -> str:
  """Render a GitHub Step Summary Markdown table for change detection."""
  scheduled_count = sum(1 for item in plan.decisions if item.run)
  total_count = len(plan.decisions)
  lines = ["## 🔮 CI Change Detection", ""]
  if plan.unconditional_reason is not None:
    lines.append(
      f"**Mode:** {plan.unconditional_reason} "
      f"(**{scheduled_count} / {total_count}** jobs scheduled)"
    )
  else:
    file_count = len(plan.changed_files)
    lines.append(
      f"**Pull Request Diff:** `{file_count}` changed file(s) · "
      f"**{scheduled_count} / {total_count}** jobs scheduled"
    )
  lines.extend(["", "| Job | Decision | Matched Trigger |", "| :--- | :--- | :--- |"])
  for item in plan.decisions:
    if item.run and item.job.os_matrix and not item.matrix_run:
      status = "▶️ Run (primary OS)"
    else:
      status = "▶️ Run" if item.run else "⏭️ Skip"
    if not item.run and item.job.dispatch_only:
      trigger = "*(workflow_dispatch only)*"
    elif item.run and not item.matched_files and plan.unconditional_reason is not None:
      trigger = "*(dispatch)*"
    else:
      trigger = _format_file_list(item.matched_files)
    lines.append(f"| {item.job.emoji} `{item.job.id}` | {status} | {trigger} |")
  lines.append("")
  return "\n".join(lines)


def resolve_job_inputs_map(
  config: CiConfig,
  all_files: tuple[str, ...],
  *,
  include_tool_deps: bool = True,
) -> dict[str, tuple[str, ...]]:
  """Resolve sorted matched input files per configured job across a full repository file list."""
  state = _compute_target_dirty_state(config.targets, all_files)
  owned = {path for files in state.direct_files.values() for path in files}
  unowned = tuple(path for path in all_files if path not in owned)
  mise_pins = _match_files(("mise.toml", "mise.lock"), all_files)
  tarski_configs = _match_files(("project.toml", "tarski.toml"), all_files)
  resolved: dict[str, tuple[str, ...]] = {}
  for job in config.jobs:
    if job.dispatch_only:
      resolved[job.id] = ()
      continue
    effective_job = job if include_tool_deps else dataclasses.replace(job, tool_deps=())
    matched = set(_evaluate_job_triggers(effective_job, state, all_files))
    matched.update(unowned)
    matched.update(mise_pins)
    if "tarski" in job.tool_deps or job.produces_tool == "tarski":
      matched.update(tarski_configs)
    resolved[job.id] = tuple(sorted(matched))
  return resolved


def match_files(patterns: Sequence[str], candidate_files: Sequence[str]) -> tuple[str, ...]:
  """Return candidate POSIX paths matching at least one canonical CI glob pattern."""
  return _match_files(tuple(patterns), tuple(candidate_files))


def _evaluate_dispatch_plan(
  config: CiConfig,
  event_name: str,
  changed_files: tuple[str, ...],
  dispatch_scope: str,
) -> DetectionPlan:
  normalized = dispatch_scope.strip() or "all"
  if normalized == "all":
    reason = f"Event is `{event_name}` (scope `all`); running all jobs unconditionally."
    decisions = tuple(
      JobDecision(job=job, run=True, matched_files=(), matrix_run=job.os_matrix)
      for job in config.jobs
    )
    return DetectionPlan(reason, changed_files, decisions)

  dispatch_ids = {job.id for job in config.jobs if job.dispatch_only}
  if normalized not in dispatch_ids:
    msg = f"Invalid CI_DISPATCH_SCOPE '{normalized}'"
    raise ValueError(msg)

  matched_by_job: dict[str, tuple[str, ...]] = {
    job.id: ("(dispatch)",) if job.id == normalized else () for job in config.jobs
  }
  matrix_by_job = {job.id: job.os_matrix and bool(matched_by_job[job.id]) for job in config.jobs}
  _apply_producer_closure(config.jobs, matched_by_job, matrix_by_job)
  reason = f"Event is `{event_name}` (scope `{normalized}`); running selected dispatch audit."
  decisions = tuple(
    JobDecision(
      job=job,
      run=bool(matched_by_job[job.id]),
      matched_files=(),
      matrix_run=matrix_by_job[job.id],
    )
    for job in config.jobs
  )
  return DetectionPlan(reason, changed_files, decisions)


@dataclasses.dataclass(frozen=True)
class _TargetDirtyState:
  direct_files: dict[str, tuple[str, ...]]
  transitive_dep_files: dict[str, tuple[str, ...]]
  transitive_artifact_files: dict[str, tuple[str, ...]]


def _compute_target_dirty_state(
  targets: dict[str, TargetNode],
  changed_files: tuple[str, ...],
) -> _TargetDirtyState:
  direct = {tid: _match_target_files(node, changed_files) for tid, node in targets.items()}
  transitive: dict[str, tuple[str, ...]] = {}
  transitive_art: dict[str, tuple[str, ...]] = {}
  for tid in targets:
    dep_anc = _collect_target_dep_ancestors(tid, targets, include_artifacts=False)
    transitive[tid] = _merge_unique_files(direct[tid], *(direct[anc] for anc in sorted(dep_anc)))
    art_anc = _collect_target_dep_ancestors(tid, targets, include_artifacts=True)
    transitive_art[tid] = _merge_unique_files(
      direct[tid], *(direct[anc] for anc in sorted(art_anc))
    )
  return _TargetDirtyState(
    direct_files=direct,
    transitive_dep_files=transitive,
    transitive_artifact_files=transitive_art,
  )


def _match_target_files(node: TargetNode, changed_files: tuple[str, ...]) -> tuple[str, ...]:
  matched = _match_files(node.paths, changed_files)
  if not node.exclude_paths or not matched:
    return matched
  excluded = set(_match_files(node.exclude_paths, matched))
  return tuple(path for path in matched if path not in excluded)


def _collect_target_dep_ancestors(
  start_id: str,
  targets: dict[str, TargetNode],
  *,
  include_artifacts: bool = False,
) -> set[str]:
  visited: set[str] = set()
  start = targets[start_id]
  stack = [*start.deps, *(start.artifact_deps if include_artifacts else ())]
  while stack:
    cur = stack.pop()
    if cur not in visited and cur in targets:
      visited.add(cur)
      cur_node = targets[cur]
      stack.extend(cur_node.deps)
      if include_artifacts:
        stack.extend(cur_node.artifact_deps)
  return visited


def _evaluate_job_triggers(
  job: JobSpec,
  state: _TargetDirtyState,
  changed_files: tuple[str, ...],
) -> tuple[str, ...]:
  chunks: list[tuple[str, ...]] = [_match_files(job.paths, changed_files)]
  dep_map = (
    state.transitive_artifact_files if job.include_artifact_deps else state.transitive_dep_files
  )
  for tid in job.targets:
    target_files = dep_map.get(tid, ())
    if job.filter_globs:
      chunks.append(_match_files(job.filter_globs, target_files))
    else:
      chunks.append(target_files)
  chunks.extend(state.transitive_dep_files.get(tool_id, ()) for tool_id in job.tool_deps)
  return _merge_unique_files(*chunks)


def _apply_producer_closure(
  jobs: tuple[JobSpec, ...],
  matched_by_job: dict[str, tuple[str, ...]],
  matrix_by_job: dict[str, bool],
) -> None:
  producers = {job.produces_tool: job.id for job in jobs if job.produces_tool is not None}
  changed = True
  while changed:
    changed = False
    for job in jobs:
      triggers = matched_by_job[job.id]
      if not triggers:
        continue
      needs_matrix = matrix_by_job[job.id]
      for tool_id in job.tool_deps:
        producer_id = producers.get(tool_id)
        if producer_id is None:
          continue
        if not matched_by_job[producer_id]:
          matched_by_job[producer_id] = triggers
          changed = True
        if needs_matrix and not matrix_by_job[producer_id]:
          matrix_by_job[producer_id] = True
          changed = True


def _merge_unique_files(*groups: tuple[str, ...]) -> tuple[str, ...]:
  seen: set[str] = set()
  ordered: list[str] = []
  for group in groups:
    for item in group:
      if item not in seen:
        seen.add(item)
        ordered.append(item)
  return tuple(ordered)


def _match_files(patterns: tuple[str, ...], changed_files: tuple[str, ...]) -> tuple[str, ...]:
  if not patterns or not changed_files:
    return ()
  literals, prefixes, suffixes, basenames, general = _classify_glob_patterns(patterns)
  return tuple(
    path
    for path in changed_files
    if (
      path in literals
      or (prefixes and path.startswith(prefixes))
      or (suffixes and path.endswith(suffixes))
      or (basenames and path.rsplit("/", 1)[-1] in basenames)
      or (general and any(_cached_posix_path(path).full_match(pat) for pat in general))
    )
  )


@functools.lru_cache(maxsize=512)
def _classify_glob_patterns(
  patterns: tuple[str, ...],
) -> tuple[frozenset[str], tuple[str, ...], tuple[str, ...], frozenset[str], tuple[str, ...]]:
  literals: set[str] = set()
  prefixes: list[str] = []
  suffixes: list[str] = []
  basenames: set[str] = set()
  general: list[str] = []
  for pat in patterns:
    if not any(ch in pat for ch in "*?["):
      literals.add(pat)
    elif (
      pat.endswith("/**")
      and (stem := pat.removesuffix("/**"))
      and not any(ch in stem for ch in "*?[")
    ):
      prefixes.append(f"{stem}/")
    elif pat.startswith("**/*.") and not any(ch in pat.removeprefix("**/*.") for ch in "*?[/"):
      suffixes.append(pat.removeprefix("**/*"))
    elif (
      pat.startswith("**/")
      and (tail := pat.removeprefix("**/"))
      and not any(ch in tail for ch in "*?[/")
    ):
      basenames.add(tail)
    else:
      general.append(pat)
  return (
    frozenset(literals),
    tuple(prefixes),
    tuple(suffixes),
    frozenset(basenames),
    tuple(general),
  )


@functools.lru_cache(maxsize=4096)
def _cached_posix_path(path: str) -> PurePosixPath:
  return PurePosixPath(path)


def _format_file_list(files: tuple[str, ...]) -> str:
  if not files:
    return "—"
  shown = ", ".join(f"`{path}`" for path in files[:MAX_TRIGGER_PREVIEW])
  extra = len(files) - MAX_TRIGGER_PREVIEW
  return f"{shown} (+{extra} more)" if extra > 0 else shown


def _is_safe_ref(value: str) -> bool:
  return bool(value) and all(ch.isascii() and (ch.isalnum() or ch in "_./-") for ch in value)


def _write_github_outputs_and_summary(
  config: CiConfig,
  plan: DetectionPlan,
  stdout: TextIO,
) -> None:
  decision_by_id = {item.job.id: item for item in plan.decisions}
  lines: list[str] = []
  for leg in expand_job_legs(config):
    decision = decision_by_id[leg.job.id]
    enabled = decision.run if leg.is_primary else decision.matrix_run
    lines.append(f"{leg.yaml_id}={'true' if enabled else 'false'}\n")
  output_lines = "".join(lines)
  github_output = os.environ.get("GITHUB_OUTPUT")
  if github_output:
    with Path(github_output).open("a", encoding="utf-8") as handle:
      handle.write(output_lines)

  summary_md = render_detection_summary(plan)
  github_summary = os.environ.get("GITHUB_STEP_SUMMARY")
  if github_summary:
    with Path(github_summary).open("a", encoding="utf-8") as handle:
      handle.write(summary_md)
  stdout.write(summary_md)


if __name__ == "__main__":
  main()
