"""Unit tests for tools.ci.gate."""

import io
import json
from pathlib import Path

import pytest

from tools.ci import config, gate


def test_gate_evaluates_success_skips_and_non_leaf_or_upstream_failures() -> None:
  live_cfg = config.load_config()
  outputs = {
    job.id: ("true" if job.id == "check-format-oxfmt" else "false") for job in live_cfg.jobs
  }

  passing_needs: dict[str, object] = {
    "determine-which-jobs": {"result": "success", "outputs": outputs},
    **{
      job.id: {"result": "success" if job.id == "check-format-oxfmt" else "skipped"}
      for job in live_cfg.jobs
    },
  }
  pass_report = gate.evaluate_gate(live_cfg, passing_needs)
  assert pass_report.passed
  assert "✅ All Checks Passed" in gate.render_gate_summary(pass_report)

  non_leaf_fail_needs: dict[str, object] = {
    "determine-which-jobs": {"result": "success", "outputs": outputs},
    **{
      job.id: {"result": "failure" if job.id == "check-format-oxfmt" else "skipped"}
      for job in live_cfg.jobs
    },
  }
  fail_report = gate.evaluate_gate(live_cfg, non_leaf_fail_needs)
  assert not fail_report.passed
  assert "❌ CI Gate Failed" in gate.render_gate_summary(fail_report)

  blocked_outputs = {**outputs, "check-lint-ts": "true"}
  blocked_needs: dict[str, object] = {
    **non_leaf_fail_needs,
    "determine-which-jobs": {"result": "success", "outputs": blocked_outputs},
  }
  blocked_report = gate.evaluate_gate(live_cfg, blocked_needs)
  assert not blocked_report.passed
  lint_row = next(row for row in blocked_report.rows if row.job.id == "check-lint-ts")
  assert "Blocked" in lint_row.badge

  cancelled_needs: dict[str, object] = {
    **passing_needs,
    "check-format-oxfmt": {"result": "cancelled"},
  }
  cancelled_report = gate.evaluate_gate(live_cfg, cancelled_needs)
  assert not cancelled_report.passed
  oxfmt_row = next(row for row in cancelled_report.rows if row.job.id == "check-format-oxfmt")
  assert "Cancelled" in oxfmt_row.badge

  det_fail_report = gate.evaluate_gate(
    live_cfg, {"determine-which-jobs": {"result": "failure", "outputs": {}}}
  )
  assert not det_fail_report.passed
  assert "| — | 🚫 Blocked" in gate.render_gate_summary(det_fail_report)


def test_gate_cli_writes_summary_and_returns_expected_exit_codes(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  err = io.StringIO()
  assert gate.run_cli(["--bad"], err_stream=err) == 2
  assert "Usage:" in err.getvalue()

  monkeypatch.delenv("NEEDS_JSON", raising=False)
  missing_err = io.StringIO()
  assert gate.run_cli([], err_stream=missing_err) == 1
  assert "NEEDS_JSON" in missing_err.getvalue()

  live_cfg = config.load_config()
  gate_sum = tmp_path / "gate_summary.md"
  needs_payload = {
    "determine-which-jobs": {
      "result": "success",
      "outputs": {job.id: "false" for job in live_cfg.jobs},
    },
    **{job.id: {"result": "skipped"} for job in live_cfg.jobs},
  }
  monkeypatch.setenv("NEEDS_JSON", json.dumps(needs_payload))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(gate_sum))
  assert gate.run_cli([], out_stream=io.StringIO()) == 0
  assert "✅ All Checks Passed" in gate_sum.read_text(encoding="utf-8")
