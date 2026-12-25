"""Unit tests for tools.ci.gate across per-OS unrolled CI lane legs."""

import io
import json
from pathlib import Path

import pytest

from tools.ci import config, gate, schema


@pytest.mark.live_repo
def test_gate_evaluates_per_os_lanes_skips_and_upstream_or_lane_failures() -> None:
  live_config = config.load_config()
  legs = schema.expand_lane_legs(live_config)
  active_lanes = {"rust", "s0-tarski", "s0-tarski-windows", "s0-tarski-macos"}
  outputs = {
    **{job.id: "false" for job in live_config.jobs},
    "check-format-rust": "true",
    "check-tarski": "true",
    **{f"lane-{leg.yaml_id}": ("true" if leg.yaml_id in active_lanes else "false") for leg in legs},
  }

  passing_needs: dict[str, object] = {
    "determine-which-jobs": {"result": "success", "outputs": outputs},
    **{
      leg.yaml_id: {"result": "success" if leg.yaml_id in active_lanes else "skipped"}
      for leg in legs
    },
  }
  pass_report = gate.evaluate_gate(live_config, passing_needs)
  assert pass_report.passed
  assert len(pass_report.rows) == len(legs)
  summary = gate.render_gate_summary(pass_report)
  assert "✅ All Checks Passed" in summary
  assert "`check-format-rust`" in summary
  assert "`check-tarski`" in summary

  primary_only_outputs = {
    **outputs,
    "lane-s0-tarski-windows": "false",
    "lane-s0-tarski-macos": "false",
  }
  primary_only_needs: dict[str, object] = {
    **passing_needs,
    "determine-which-jobs": {"result": "success", "outputs": primary_only_outputs},
    "s0-tarski-windows": {"result": "skipped"},
    "s0-tarski-macos": {"result": "skipped"},
  }
  primary_only_report = gate.evaluate_gate(live_config, primary_only_needs)
  assert primary_only_report.passed
  win_skipped_row = next(
    row for row in primary_only_report.rows if row.yaml_id == "s0-tarski-windows"
  )
  assert not win_skipped_row.scheduled
  assert "Skipped" in win_skipped_row.badge

  win_leg_fail_needs: dict[str, object] = {
    **passing_needs,
    "s0-tarski-windows": {"result": "failure"},
  }
  win_fail_report = gate.evaluate_gate(live_config, win_leg_fail_needs)
  assert not win_fail_report.passed
  assert "❌ CI Gate Failed" in gate.render_gate_summary(win_fail_report)
  ubuntu_row = next(row for row in win_fail_report.rows if row.yaml_id == "s0-tarski")
  win_row = next(row for row in win_fail_report.rows if row.yaml_id == "s0-tarski-windows")
  assert ubuntu_row.passed
  assert not win_row.passed
  assert "Failed" in win_row.badge

  blocked_outputs = {**outputs, "check-deep-native": "true", "lane-deep-native": "true"}
  blocked_needs: dict[str, object] = {
    **passing_needs,
    "determine-which-jobs": {"result": "success", "outputs": blocked_outputs},
    "s0-tarski": {"result": "failure"},
    "deep-native": {"result": "skipped"},
  }
  blocked_report = gate.evaluate_gate(live_config, blocked_needs)
  assert not blocked_report.passed
  deep_row = next(row for row in blocked_report.rows if row.yaml_id == "deep-native")
  assert "Blocked" in deep_row.badge

  cancelled_needs: dict[str, object] = {
    **passing_needs,
    "rust": {"result": "cancelled"},
  }
  cancelled_report = gate.evaluate_gate(live_config, cancelled_needs)
  assert not cancelled_report.passed
  rust_row = next(row for row in cancelled_report.rows if row.yaml_id == "rust")
  assert "Cancelled" in rust_row.badge

  det_fail_report = gate.evaluate_gate(
    live_config, {"determine-which-jobs": {"result": "failure", "outputs": {}}}
  )
  assert not det_fail_report.passed
  assert "| — | 🚫 Blocked" in gate.render_gate_summary(det_fail_report)


@pytest.mark.live_repo
def test_gate_cli_writes_summary_and_returns_expected_exit_codes(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  error = io.StringIO()
  assert gate.run_cli(["--bad"], error_stream=error) == 2
  assert "Usage:" in error.getvalue()

  monkeypatch.delenv("NEEDS_JSON", raising=False)
  missing_error = io.StringIO()
  assert gate.run_cli([], error_stream=missing_error) == 1
  assert "NEEDS_JSON" in missing_error.getvalue()

  live_config = config.load_config()
  legs = schema.expand_lane_legs(live_config)
  gate_sum = tmp_path / "gate_summary.md"
  needs_payload = {
    "determine-which-jobs": {
      "result": "success",
      "outputs": {
        **{job.id: "false" for job in live_config.jobs},
        **{f"lane-{leg.yaml_id}": "false" for leg in legs},
      },
    },
    **{leg.yaml_id: {"result": "skipped"} for leg in legs},
  }
  monkeypatch.setenv("NEEDS_JSON", json.dumps(needs_payload))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(gate_sum))
  assert gate.run_cli([], out_stream=io.StringIO()) == 0
  assert "✅ All Checks Passed" in gate_sum.read_text(encoding="utf-8")
