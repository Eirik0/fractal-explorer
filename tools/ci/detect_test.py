"""Unit tests for tools.ci.detect."""

import io
import subprocess
from pathlib import Path

import pytest

from tools.ci import config, detect, git_cli


def test_change_detection_modes_and_git_diff_invocation(monkeypatch: pytest.MonkeyPatch) -> None:
  live_cfg = config.load_config()
  dispatch_plan = detect.evaluate_changes(live_cfg, "workflow_dispatch", ())
  assert all(item.run for item in dispatch_plan.decisions)

  infra_plan = detect.evaluate_changes(live_cfg, "pull_request", (".github/ci.toml",))
  assert all(item.run for item in infra_plan.decisions)

  rust_only_plan = detect.evaluate_changes(
    live_cfg, "pull_request", ("crates/fractal_server/src/main.rs",)
  )
  scheduled = {item.job.id for item in rust_only_plan.decisions if item.run}
  assert scheduled == {
    "check-spelling",
    "check-format-rust",
    "check-lint-rust",
    "check-tests-rust",
    "check-deep",
    "build-release",
  }
  summary = detect.render_detection_summary(rust_only_plan)
  assert "**6 / 22**" in summary
  assert "`crates/fractal_server/src/main.rs`" in summary

  lock_plan = detect.evaluate_changes(live_cfg, "pull_request", ("Cargo.lock",))
  assert "check-deny" in {item.job.id for item in lock_plan.decisions if item.run}

  recorded_cmds: list[list[str]] = []

  def fake_run(cmd: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    recorded_cmds.append(cmd)
    return subprocess.CompletedProcess(cmd, 0, "old/a.ts\0new/a.ts\0", "")

  monkeypatch.setattr(git_cli.subprocess, "run", fake_run)
  assert detect.collect_pr_changed_files(config.REPO_ROOT, "main") == ("new/a.ts", "old/a.ts")
  assert Path(recorded_cmds[0][0]).is_absolute()
  assert "--no-renames" in recorded_cmds[0]

  with pytest.raises(ValueError, match="Invalid GITHUB_BASE_REF"):
    detect.collect_pr_changed_files(config.REPO_ROOT, "--evil-flag")


def test_detect_cli_outputs_and_exit_codes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
  err = io.StringIO()
  assert detect.run_cli(["--unexpected"], err_stream=err) == 2
  assert "Usage:" in err.getvalue()

  out_file = tmp_path / "output.txt"
  sum_file = tmp_path / "summary.md"
  monkeypatch.setenv("GITHUB_EVENT_NAME", "workflow_dispatch")
  monkeypatch.setenv("GITHUB_OUTPUT", str(out_file))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(sum_file))
  stdout = io.StringIO()
  assert detect.run_cli([], out_stream=stdout) == 0
  assert "check-spelling=true\n" in out_file.read_text(encoding="utf-8")
  assert "## 🔮 CI Change Detection" in sum_file.read_text(encoding="utf-8")

  monkeypatch.setenv("GITHUB_EVENT_NAME", "pull_request")
  monkeypatch.setenv("GITHUB_BASE_REF", "--bad-ref")
  fail_err = io.StringIO()
  assert detect.run_cli([], err_stream=fail_err) == 1
  assert "Invalid GITHUB_BASE_REF" in fail_err.getvalue()
