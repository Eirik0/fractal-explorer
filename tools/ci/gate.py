"""Evaluate final CI job statuses across per-OS unrolled legs and render the gate scorecard."""

import dataclasses
import os
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import TextIO, cast

from tools.ci.config import (
  DEFAULT_CONFIG_PATH,
  REPO_ROOT,
  CiConfig,
  JobSpec,
  expand_job_legs,
  load_config,
)
from tools.ci.decoders import load_json_object


USAGE = "Usage: python -m tools.ci.gate"
FAILURE_RESULT_BADGES: dict[str, str] = {
  "failure": "❌ Failed",
  "cancelled": "⏹️ Cancelled",
}


@dataclasses.dataclass(frozen=True)
class GateRow:
  """Evaluated outcome for a single per-OS unrolled CI job leg."""

  yaml_id: str
  job: JobSpec
  runner_name: str
  scheduled: bool
  passed: bool
  badge: str


@dataclasses.dataclass(frozen=True)
class GateReport:
  """Aggregated outcome for the entire CI workflow run."""

  determine_result: str
  rows: tuple[GateRow, ...]
  passed: bool


def main() -> None:
  """CLI entrypoint executed by the terminal ci-gate job."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Evaluate NEEDS_JSON and return 0 when all checks pass, 1 on failure, or 2 on usage error."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  raw_args = sys.argv[1:] if argv is None else argv
  if raw_args:
    stderr.write(f"{USAGE}\n")
    return 2

  raw_needs = os.environ.get("NEEDS_JSON", "")
  if not raw_needs:
    stderr.write("NEEDS_JSON environment variable is required\n")
    return 1

  try:
    needs_context = load_json_object(raw_needs)
    config = load_config(DEFAULT_CONFIG_PATH, REPO_ROOT)
    report = evaluate_gate(config, needs_context)
    summary_md = render_gate_summary(report)
    github_summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if github_summary:
      with Path(github_summary).open("a", encoding="utf-8") as handle:
        handle.write(summary_md)
  except (OSError, TypeError, ValueError) as error:
    stderr.write(f"CI gate evaluation failed: {error}\n")
    return 1

  stdout.write(summary_md)
  return 0 if report.passed else 1


def evaluate_gate(config: CiConfig, needs_context: dict[str, object]) -> GateReport:
  """Verify that determine-which-jobs and every scheduled per-OS CI job leg succeeded."""
  determine_entry = cast("dict[str, object]", needs_context.get("determine-which-jobs", {}))
  determine_result = str(determine_entry.get("result", "missing"))
  determine_ok = determine_result == "success"
  outputs = cast("dict[str, str]", determine_entry.get("outputs", {}))

  rows: list[GateRow] = []
  for leg in expand_job_legs(config):
    scheduled = outputs.get(leg.yaml_id) == "true"
    job_entry = cast("dict[str, object]", needs_context.get(leg.yaml_id, {}))
    result = str(job_entry.get("result", "missing"))
    row_ok, badge = _classify_job(determine_ok, scheduled, result)
    rows.append(
      GateRow(
        yaml_id=leg.yaml_id,
        job=leg.job,
        runner_name=leg.runner.name,
        scheduled=scheduled,
        passed=row_ok,
        badge=badge,
      )
    )

  all_ok = determine_ok and all(row.passed for row in rows)
  return GateReport(determine_result=determine_result, rows=tuple(rows), passed=all_ok)


def render_gate_summary(report: GateReport) -> str:
  """Render a GitHub Step Summary Markdown scorecard for the terminal ci-gate job."""
  headline = "✅ All Checks Passed" if report.passed else "❌ CI Gate Failed"
  passed_count = sum(1 for row in report.rows if row.passed and row.scheduled)
  skipped_count = sum(1 for row in report.rows if row.passed and not row.scheduled)
  failed_count = sum(1 for row in report.rows if not row.passed)

  lines = [
    f"## 🏁 CI Gate — {headline}",
    "",
    (
      f"**Summary:** `{passed_count}` passed · `{skipped_count}` skipped · "
      f"`{failed_count}` failed/blocked"
    ),
    "",
    "| Job | Runner | Scheduled | Result |",
    "| :--- | :--- | :--- | :--- |",
  ]
  det_badge = (
    "✅ Passed" if report.determine_result == "success" else f"❌ `{report.determine_result}`"
  )
  lines.append(f"| 🔮 `determine-which-jobs` | 🐧 ubuntu | Yes | {det_badge} |")
  for row in report.rows:
    sched_text = "—" if report.determine_result != "success" else ("Yes" if row.scheduled else "No")
    lines.append(
      f"| {row.job.emoji} `{row.yaml_id}` | {row.runner_name} | {sched_text} | {row.badge} |"
    )
  lines.append("")
  return "\n".join(lines)


def _classify_job(determine_ok: bool, scheduled: bool, result: str) -> tuple[bool, str]:
  if not determine_ok:
    return False, "🚫 Blocked (`determine-which-jobs` failed)"
  if scheduled and result == "success":
    return True, "✅ Passed"
  if not scheduled and result == "skipped":
    return True, "⏭️ Skipped"
  if scheduled and result == "skipped":
    return False, "🚫 Blocked (upstream failed)"
  return False, FAILURE_RESULT_BADGES.get(result, f"❌ Unexpected (`{result}`)")


if __name__ == "__main__":
  main()
