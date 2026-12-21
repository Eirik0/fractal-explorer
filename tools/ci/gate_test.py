"""Unit tests for tools.ci.gate across per-OS unrolled CI job legs."""

import io
import json
from pathlib import Path

import pytest

from tools.ci import config, gate


@pytest.mark.live_repo
def test_gate_evaluates_per_os_legs_skips_and_non_leaf_or_upstream_failures() -> None:
  live_cfg = config.load_config()
  legs = config.expand_job_legs(live_cfg)
  outputs = {
    leg.yaml_id: ("true" if leg.job.id in {"check-format-rust", "check-tarski"} else "false")
    for leg in legs
  }

  passing_needs: dict[str, object] = {
    "determine-which-jobs": {"result": "success", "outputs": outputs},
    **{
      leg.yaml_id: {
        "result": "success" if leg.job.id in {"check-format-rust", "check-tarski"} else "skipped"
      }
      for leg in legs
    },
  }
  pass_report = gate.evaluate_gate(live_cfg, passing_needs)
  assert pass_report.passed
  assert len(pass_report.rows) == len(legs)
  assert "✅ All Checks Passed" in gate.render_gate_summary(pass_report)

  primary_only_outputs = {
    **outputs,
    "check-tarski-windows": "false",
    "check-tarski-macos": "false",
  }
  primary_only_needs: dict[str, object] = {
    **passing_needs,
    "determine-which-jobs": {"result": "success", "outputs": primary_only_outputs},
    "check-tarski-windows": {"result": "skipped"},
    "check-tarski-macos": {"result": "skipped"},
  }
  primary_only_report = gate.evaluate_gate(live_cfg, primary_only_needs)
  assert primary_only_report.passed
  win_skipped_row = next(
    row for row in primary_only_report.rows if row.yaml_id == "check-tarski-windows"
  )
  assert not win_skipped_row.scheduled
  assert "Skipped" in win_skipped_row.badge

  win_leg_fail_needs: dict[str, object] = {
    **passing_needs,
    "check-tarski-windows": {"result": "failure"},
  }
  win_fail_report = gate.evaluate_gate(live_cfg, win_leg_fail_needs)
  assert not win_fail_report.passed
  assert "❌ CI Gate Failed" in gate.render_gate_summary(win_fail_report)
  ubuntu_row = next(row for row in win_fail_report.rows if row.yaml_id == "check-tarski")
  win_row = next(row for row in win_fail_report.rows if row.yaml_id == "check-tarski-windows")
  assert ubuntu_row.passed
  assert not win_row.passed
  assert "Failed" in win_row.badge

  blocked_outputs = {**outputs, "check-thresholds": "true"}
  blocked_needs: dict[str, object] = {
    **passing_needs,
    "determine-which-jobs": {"result": "success", "outputs": blocked_outputs},
    "check-tarski": {"result": "failure"},
    "check-thresholds": {"result": "skipped"},
  }
  blocked_report = gate.evaluate_gate(live_cfg, blocked_needs)
  assert not blocked_report.passed
  thresh_row = next(row for row in blocked_report.rows if row.yaml_id == "check-thresholds")
  assert "Blocked" in thresh_row.badge

  cancelled_needs: dict[str, object] = {
    **passing_needs,
    "check-format-rust": {"result": "cancelled"},
  }
  cancelled_report = gate.evaluate_gate(live_cfg, cancelled_needs)
  assert not cancelled_report.passed
  rustfmt_row = next(row for row in cancelled_report.rows if row.yaml_id == "check-format-rust")
  assert "Cancelled" in rustfmt_row.badge

  det_fail_report = gate.evaluate_gate(
    live_cfg, {"determine-which-jobs": {"result": "failure", "outputs": {}}}
  )
  assert not det_fail_report.passed
  assert "| — | 🚫 Blocked" in gate.render_gate_summary(det_fail_report)


@pytest.mark.live_repo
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
  legs = config.expand_job_legs(live_cfg)
  gate_sum = tmp_path / "gate_summary.md"
  needs_payload = {
    "determine-which-jobs": {
      "result": "success",
      "outputs": {leg.yaml_id: "false" for leg in legs},
    },
    **{leg.yaml_id: {"result": "skipped"} for leg in legs},
  }
  monkeypatch.setenv("NEEDS_JSON", json.dumps(needs_payload))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(gate_sum))
  assert gate.run_cli([], out_stream=io.StringIO()) == 0
  assert "✅ All Checks Passed" in gate_sum.read_text(encoding="utf-8")
