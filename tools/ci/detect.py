"""Evaluate changed files against .github/ci.toml and emit GitHub Actions outputs and summaries."""

import dataclasses
import os
import re
import subprocess
import sys
from collections.abc import Sequence
from pathlib import Path, PurePosixPath
from typing import TextIO

from tools.ci.config import DEFAULT_CONFIG_PATH, REPO_ROOT, CiConfig, JobSpec, load_config


SAFE_REF_RE = re.compile(r"^[A-Za-z0-9_./-]+$")
MAX_TRIGGER_PREVIEW = 2
USAGE = "Usage: python -m tools.ci.detect"


@dataclasses.dataclass(frozen=True)
class JobDecision:
  """Scheduling decision and matched file triggers for a single CI job."""

  job: JobSpec
  run: bool
  matched_files: tuple[str, ...]


@dataclasses.dataclass(frozen=True)
class DetectionPlan:
  """Full change-detection evaluation across all configured CI jobs."""

  unconditional_reason: str | None
  changed_files: tuple[str, ...]
  decisions: tuple[JobDecision, ...]


def _match_files(patterns: tuple[str, ...], changed_files: tuple[str, ...]) -> tuple[str, ...]:
  matched: list[str] = []
  for path in changed_files:
    posix = PurePosixPath(path)
    if any(posix.full_match(pat) for pat in patterns):
      matched.append(path)
  return tuple(matched)


def evaluate_changes(
  config: CiConfig,
  event_name: str,
  changed_files: tuple[str, ...],
) -> DetectionPlan:
  """Determine which CI jobs must run for a GitHub event and set of changed paths."""
  if event_name != "pull_request":
    reason = f"Event is `{event_name}`; running all jobs unconditionally."
    decisions = tuple(JobDecision(job=job, run=True, matched_files=()) for job in config.jobs)
    return DetectionPlan(reason, changed_files, decisions)

  infra_matches = _match_files(config.always_trigger_paths, changed_files)
  if infra_matches:
    preview = _format_file_list(infra_matches)
    reason = f"CI infrastructure changed ({preview}); running all jobs."
    decisions = tuple(JobDecision(job=job, run=True, matched_files=infra_matches) for job in config.jobs)
    return DetectionPlan(reason, changed_files, decisions)

  decisions = tuple(
    JobDecision(job=job, run=bool(matches), matched_files=matches)
    for job in config.jobs
    for matches in (_match_files(job.paths, changed_files),)
  )
  return DetectionPlan(None, changed_files, decisions)


def _format_file_list(files: tuple[str, ...]) -> str:
  if not files:
    return "—"
  shown = ", ".join(f"`{path}`" for path in files[:MAX_TRIGGER_PREVIEW])
  extra = len(files) - MAX_TRIGGER_PREVIEW
  return f"{shown} (+{extra} more)" if extra > 0 else shown


def render_detection_summary(plan: DetectionPlan) -> str:
  """Render a GitHub Step Summary Markdown table for change detection."""
  scheduled_count = sum(1 for item in plan.decisions if item.run)
  total_count = len(plan.decisions)
  lines = ["## 🔮 CI Change Detection", ""]
  if plan.unconditional_reason is not None:
    lines.append(f"**Mode:** {plan.unconditional_reason} (**{scheduled_count} / {total_count}** jobs scheduled)")
  else:
    file_count = len(plan.changed_files)
    lines.append(
      f"**Pull Request Diff:** `{file_count}` changed file(s) · **{scheduled_count} / {total_count}** jobs scheduled"
    )
  lines.extend(["", "| Job | Decision | Matched Trigger |", "| :--- | :--- | :--- |"])
  for item in plan.decisions:
    status = "▶️ Run" if item.run else "⏭️ Skip"
    trigger = (
      "*(all jobs)*"
      if item.run and not item.matched_files and plan.unconditional_reason is not None
      else _format_file_list(item.matched_files)
    )
    lines.append(f"| {item.job.emoji} `{item.job.id}` | {status} | {trigger} |")
  lines.append("")
  return "\n".join(lines)


def collect_pr_changed_files(repo_root: Path, base_ref: str) -> tuple[str, ...]:
  """Return sorted POSIX paths changed between origin/<base_ref> and HEAD."""
  if not base_ref or base_ref.startswith("-") or not SAFE_REF_RE.match(base_ref):
    msg = f"Invalid GITHUB_BASE_REF '{base_ref}'"
    raise ValueError(msg)
  raw = subprocess.check_output(
    [
      "git",
      "-C",
      str(repo_root),
      "-c",
      "core.quotePath=false",
      "diff",
      "--name-only",
      "--no-renames",
      "-z",
      f"origin/{base_ref}...HEAD",
    ],
    text=True,
    encoding="utf-8",
  )
  paths = sorted({entry for entry in raw.split("\0") if entry})
  return tuple(paths)


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Execute CI change detection and return 0 on success, 1 on runtime error, or 2 on usage error."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  raw_args = sys.argv[1:] if argv is None else argv
  if raw_args:
    stderr.write(f"{USAGE}\n")
    return 2

  try:
    config = load_config(DEFAULT_CONFIG_PATH, REPO_ROOT)
    event_name = os.environ.get("GITHUB_EVENT_NAME", "local")
    changed_files = (
      collect_pr_changed_files(REPO_ROOT, os.environ.get("GITHUB_BASE_REF", "main")) if event_name == "pull_request" else ()
    )
    plan = evaluate_changes(config, event_name, changed_files)

    output_lines = "".join(f"{item.job.id}={'true' if item.run else 'false'}\n" for item in plan.decisions)
    github_output = os.environ.get("GITHUB_OUTPUT")
    if github_output:
      with Path(github_output).open("a", encoding="utf-8") as handle:
        handle.write(output_lines)

    summary_md = render_detection_summary(plan)
    github_summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if github_summary:
      with Path(github_summary).open("a", encoding="utf-8") as handle:
        handle.write(summary_md)
  except (OSError, RuntimeError, ValueError, subprocess.CalledProcessError) as err:
    stderr.write(f"CI change detection failed: {err}\n")
    return 1

  stdout.write(output_lines)
  return 0


def main() -> None:
  """CLI entrypoint executed by the determine-which-jobs CI step."""
  sys.exit(run_cli())


if __name__ == "__main__":
  main()
