"""Evaluate changed files against project.toml Target-DAG and lane-packed .github/ci.toml."""

import dataclasses
import functools
import os
import sys
from collections.abc import Sequence
from pathlib import Path, PurePosixPath
from typing import TextIO

from tools.ci import git_cli
from tools.ci.config import DEFAULT_CONFIG_PATH, REPO_ROOT, load_config
from tools.ci.schema import CiConfig, ExpandedLaneLeg, JobSpec, expand_lane_legs
from tools.ci.targets import TargetNode


MAX_TRIGGER_PREVIEW = 2
USAGE = "Usage: python -m tools.ci.detect"


@dataclasses.dataclass(frozen=True)
class JobDecision:
  """Scheduling decision and matched file triggers for a single fine-grained check."""

  job: JobSpec
  run: bool
  matched_files: tuple[str, ...]


@dataclasses.dataclass(frozen=True)
class LaneDecision:
  """Scheduling decision and active checks for a single expanded per-OS lane leg."""

  leg: ExpandedLaneLeg
  scheduled_checks: tuple[str, ...]

  @property
  def run(self) -> bool:
    """Return whether at least one check is scheduled for this lane leg."""
    return bool(self.scheduled_checks)


@dataclasses.dataclass(frozen=True)
class DetectionPlan:
  """Full change-detection evaluation across all configured checks and runner lanes."""

  unconditional_reason: str | None
  changed_files: tuple[str, ...]
  decisions: tuple[JobDecision, ...]
  lane_decisions: tuple[LaneDecision, ...]


def main() -> None:
  """CLI entrypoint executed by determine-which-jobs in GitHub Actions."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Evaluate PR changes, write GitHub outputs and summary, and return 0/1/2 exit code."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  raw_args = sys.argv[1:] if argv is None else argv
  if raw_args:
    stderr.write(f"{USAGE}\n")
    return 2

  event_name = os.environ.get("GITHUB_EVENT_NAME", "workflow_dispatch")
  base_ref = os.environ.get("GITHUB_BASE_REF", "main")
  try:
    config = load_config(DEFAULT_CONFIG_PATH, REPO_ROOT)
    changed = collect_pr_changed_files(REPO_ROOT, base_ref) if event_name == "pull_request" else ()
    plan = evaluate_changes(config, event_name, changed)
    _write_github_outputs_and_summary(plan, stdout)
  except (OSError, RuntimeError, ValueError) as error:
    stderr.write(f"CI change detection failed: {error}\n")
    return 1
  return 0


def collect_pr_changed_files(repo_root: Path, base_ref: str) -> tuple[str, ...]:
  """Return sorted POSIX paths changed between origin/<base_ref> and HEAD."""
  if not base_ref or base_ref.startswith("-") or not _is_safe_ref(base_ref):
    message = f"Invalid GITHUB_BASE_REF '{base_ref}'"
    raise ValueError(message)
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
) -> DetectionPlan:
  """Determine scheduled fine-grained checks and per-OS lanes using Target-DAG propagation."""
  unconditional_reason: str | None = None
  if event_name != "pull_request":
    pr_only_jobs = _collect_pr_only_job_ids(config)
    unconditional_reason = (
      f"Event is `{event_name}`; running all non-PR-only checks and lanes unconditionally."
    )
    decisions = tuple(
      JobDecision(job=job, run=job.id not in pr_only_jobs, matched_files=()) for job in config.jobs
    )
  else:
    infra_matches = _match_files(config.always_trigger_paths, changed_files)
    if infra_matches:
      preview = _format_file_list(infra_matches)
      unconditional_reason = (
        f"CI infrastructure changed ({preview}); running all PR checks and lanes."
      )
      decisions = tuple(
        JobDecision(job=job, run=True, matched_files=infra_matches) for job in config.jobs
      )
    else:
      target_state = _compute_target_dirty_state(config.targets, changed_files)
      owned = {file_path for files in target_state.direct_files.values() for file_path in files}
      unowned = tuple(path for path in changed_files if path not in owned)
      if unowned:
        preview = _format_file_list(unowned)
        unconditional_reason = (
          f"Unowned paths outside `[[targets]]` ({preview}); running all PR checks and lanes."
        )
        decisions = tuple(
          JobDecision(job=job, run=True, matched_files=unowned) for job in config.jobs
        )
      else:
        decisions = tuple(
          JobDecision(
            job=job,
            run=bool(matched),
            matched_files=matched,
          )
          for job in config.jobs
          for matched in (_evaluate_job_triggers(job, target_state, changed_files),)
        )

  lane_decisions = _evaluate_lane_decisions(config, event_name, decisions)
  return DetectionPlan(unconditional_reason, changed_files, decisions, lane_decisions)


def render_detection_summary(plan: DetectionPlan) -> str:
  """Render a GitHub Step Summary Markdown report for lane and check scheduling."""
  scheduled_checks = sum(1 for item in plan.decisions if item.run)
  total_checks = len(plan.decisions)
  scheduled_lanes = sum(1 for item in plan.lane_decisions if item.run)
  total_lanes = len(plan.lane_decisions)
  lines = ["## 🔮 CI Change Detection", ""]
  if plan.unconditional_reason is not None:
    lines.append(
      f"**Mode:** {plan.unconditional_reason} "
      f"(**{scheduled_checks} / {total_checks}** checks · "
      f"**{scheduled_lanes} / {total_lanes}** lanes scheduled)"
    )
  else:
    file_count = len(plan.changed_files)
    lines.append(
      f"**Pull Request Diff:** `{file_count}` changed file(s) · "
      f"**{scheduled_checks} / {total_checks}** checks · "
      f"**{scheduled_lanes} / {total_lanes}** lanes scheduled"
    )

  lines.extend(
    [
      "",
      "### 🚀 Scheduled Lanes",
      "",
      "| Lane | Runner | Decision | Scheduled Checks |",
      "| :--- | :--- | :--- | :--- |",
    ]
  )
  for lane_item in plan.lane_decisions:
    status = "▶️ Run" if lane_item.run else "⏭️ Skip"
    checks_text = (
      ", ".join(f"`{check_id}`" for check_id in lane_item.scheduled_checks)
      if lane_item.scheduled_checks
      else "—"
    )
    lines.append(
      f"| {lane_item.leg.lane.emoji} `{lane_item.leg.yaml_id}` | "
      f"{lane_item.leg.runner.name} | {status} | {checks_text} |"
    )

  lines.extend(
    [
      "",
      "### 🔎 Check Triggers",
      "",
      "| Check | Decision | Matched Trigger |",
      "| :--- | :--- | :--- |",
    ]
  )
  for item in plan.decisions:
    status = "▶️ Run" if item.run else "⏭️ Skip"
    if item.run and not item.matched_files and plan.unconditional_reason is not None:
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
  owned = {file_path for files in state.direct_files.values() for file_path in files}
  unowned = tuple(path for path in all_files if path not in owned)
  mise_pins = _match_files(("mise.toml", "mise.lock"), all_files)
  tarski_configs = _match_files(("project.toml", "tarski.toml"), all_files)
  resolved: dict[str, tuple[str, ...]] = {}
  for job in config.jobs:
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


@dataclasses.dataclass(frozen=True)
class _TargetDirtyState:
  direct_files: dict[str, tuple[str, ...]]
  transitive_dep_files: dict[str, tuple[str, ...]]
  transitive_artifact_files: dict[str, tuple[str, ...]]


def _collect_pr_only_job_ids(config: CiConfig) -> frozenset[str]:
  owning_pr_flags: dict[str, list[bool]] = {}
  for lane in config.lanes:
    for check_id in lane.checks:
      owning_pr_flags.setdefault(check_id, []).append(lane.pr_only)
  return frozenset(check_id for check_id, flags in owning_pr_flags.items() if flags and all(flags))


def _evaluate_lane_decisions(
  config: CiConfig,
  event_name: str,
  decisions: tuple[JobDecision, ...],
) -> tuple[LaneDecision, ...]:
  run_by_id = {item.job.id: item.run for item in decisions}
  lane_decisions: list[LaneDecision] = []
  for leg in expand_lane_legs(config):
    if leg.lane.pr_only and event_name != "pull_request":
      scheduled: tuple[str, ...] = ()
    else:
      scheduled = tuple(check_id for check_id in leg.lane.checks if run_by_id.get(check_id, False))
    lane_decisions.append(LaneDecision(leg=leg, scheduled_checks=scheduled))
  return tuple(lane_decisions)


def _compute_target_dirty_state(
  targets: dict[str, TargetNode],
  changed_files: tuple[str, ...],
) -> _TargetDirtyState:
  direct = {
    target_id: _match_target_files(node, changed_files) for target_id, node in targets.items()
  }
  transitive: dict[str, tuple[str, ...]] = {}
  transitive_artifact: dict[str, tuple[str, ...]] = {}
  for target_id in targets:
    dep_ancestors = _collect_target_dep_ancestors(target_id, targets, include_artifacts=False)
    transitive[target_id] = _merge_unique_files(
      direct[target_id], *(direct[ancestor] for ancestor in sorted(dep_ancestors))
    )
    artifact_ancestors = _collect_target_dep_ancestors(target_id, targets, include_artifacts=True)
    transitive_artifact[target_id] = _merge_unique_files(
      direct[target_id], *(direct[ancestor] for ancestor in sorted(artifact_ancestors))
    )
  return _TargetDirtyState(
    direct_files=direct,
    transitive_dep_files=transitive,
    transitive_artifact_files=transitive_artifact,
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
    current = stack.pop()
    if current not in visited and current in targets:
      visited.add(current)
      current_node = targets[current]
      stack.extend(current_node.deps)
      if include_artifacts:
        stack.extend(current_node.artifact_deps)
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
  for target_id in job.targets:
    target_files = dep_map.get(target_id, ())
    if job.filter_globs:
      chunks.append(_match_files(job.filter_globs, target_files))
    else:
      chunks.append(target_files)
  chunks.extend(state.transitive_dep_files.get(tool_id, ()) for tool_id in job.tool_deps)
  return _merge_unique_files(*chunks)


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
      or (general and any(_cached_posix_path(path).full_match(pattern) for pattern in general))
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
  for pattern in patterns:
    if not any(char in pattern for char in "*?["):
      literals.add(pattern)
    elif (
      pattern.endswith("/**")
      and (stem := pattern.removesuffix("/**"))
      and not any(char in stem for char in "*?[")
    ):
      prefixes.append(f"{stem}/")
    elif pattern.startswith("**/*.") and not any(
      char in pattern.removeprefix("**/*.") for char in "*?[/"
    ):
      suffixes.append(pattern.removeprefix("**/*"))
    elif (
      pattern.startswith("**/")
      and (tail := pattern.removeprefix("**/"))
      and not any(char in tail for char in "*?[/")
    ):
      basenames.add(tail)
    else:
      general.append(pattern)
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
  shown = ", ".join(f"`{file_path}`" for file_path in files[:MAX_TRIGGER_PREVIEW])
  extra = len(files) - MAX_TRIGGER_PREVIEW
  return f"{shown} (+{extra} more)" if extra > 0 else shown


def _is_safe_ref(value: str) -> bool:
  return bool(value) and all(
    char.isascii() and (char.isalnum() or char in "_./-") for char in value
  )


def _write_github_outputs_and_summary(plan: DetectionPlan, stdout: TextIO) -> None:
  lines = [
    *(f"{item.job.id}={'true' if item.run else 'false'}\n" for item in plan.decisions),
    *(
      f"lane-{lane_item.leg.yaml_id}={'true' if lane_item.run else 'false'}\n"
      for lane_item in plan.lane_decisions
    ),
  ]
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
