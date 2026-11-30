"""Evaluate final CI job statuses and render the terminal gate scorecard."""

import dataclasses
import json
import os
import sys
from pathlib import Path
from typing import cast

from tools.ci.config import DEFAULT_CONFIG_PATH, REPO_ROOT, CiConfig, JobSpec, load_config


@dataclasses.dataclass(frozen=True)
class GateRow:
  """Evaluated outcome for a single configured CI job."""

  job: JobSpec
  scheduled: bool
  passed: bool
  badge: str


@dataclasses.dataclass(frozen=True)
class GateReport:
  """Aggregated outcome for the entire CI workflow run."""

  determine_result: str
  rows: tuple[GateRow, ...]
  passed: bool


FAILURE_RESULT_BADGES: dict[str, str] = {
  "failure": "❌ Failed",
  "cancelled": "⏹️ Cancelled",
}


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


def evaluate_gate(config: CiConfig, needs_context: dict[str, object]) -> GateReport:
  """Verify that determine-which-jobs and every scheduled CI job succeeded."""
  determine_entry = cast("dict[str, object]", needs_context.get("determine-which-jobs", {}))
  determine_result = str(determine_entry.get("result", "missing"))
  determine_ok = determine_result == "success"
  outputs = cast("dict[str, str]", determine_entry.get("outputs", {}))

  rows: list[GateRow] = []
  for job in config.jobs:
    scheduled = outputs.get(job.id) == "true"
    job_entry = cast("dict[str, object]", needs_context.get(job.id, {}))
    result = str(job_entry.get("result", "missing"))
    row_ok, badge = _classify_job(determine_ok, scheduled, result)
    rows.append(GateRow(job=job, scheduled=scheduled, passed=row_ok, badge=badge))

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
    f"**Summary:** `{passed_count}` passed · `{skipped_count}` skipped · `{failed_count}` failed/blocked",
    "",
    "| Job | Scheduled | Result |",
    "| :--- | :--- | :--- |",
  ]
  det_badge = "✅ Passed" if report.determine_result == "success" else f"❌ `{report.determine_result}`"
  lines.append(f"| 🔮 `determine-which-jobs` | Yes | {det_badge} |")
  for row in report.rows:
    sched_text = "—" if report.determine_result != "success" else ("Yes" if row.scheduled else "No")
    lines.append(f"| {row.job.emoji} `{row.job.id}` | {sched_text} | {row.badge} |")
  lines.append("")
  return "\n".join(lines)


def main() -> None:
  """CLI entrypoint executed by the terminal ci-gate job."""
  raw_needs = os.environ.get("NEEDS_JSON", "")
  if not raw_needs:
    sys.exit("NEEDS_JSON environment variable is required")
  needs_context = cast("dict[str, object]", json.loads(raw_needs))
  config = load_config(DEFAULT_CONFIG_PATH, REPO_ROOT)
  report = evaluate_gate(config, needs_context)
  summary_md = render_gate_summary(report)

  github_summary = os.environ.get("GITHUB_STEP_SUMMARY")
  if github_summary:
    with Path(github_summary).open("a", encoding="utf-8") as handle:
      handle.write(summary_md)

  sys.stdout.write(summary_md)
  if not report.passed:
    sys.exit(1)


if __name__ == "__main__":
  main()
