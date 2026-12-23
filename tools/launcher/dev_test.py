"""Unit tests for tools.launcher.dev CLI argument parsing and open_browser forwarding."""

import io
from collections.abc import Callable
from typing import ClassVar

import pytest

from tools.launcher import dev, processes
from tools.launcher.server_launcher import Server


class _RecordingLauncher:
  recorded: ClassVar[list[tuple[str, list[Server], bool | Callable[[str], bool]]]] = []

  def __init__(
    self,
    url: str,
    servers: list[Server],
    open_browser: bool | Callable[[str], bool] = True,
  ) -> None:
    self.recorded.append((url, servers, open_browser))

  def start_servers_and_launch_browser(self) -> int:
    return 0


def test_dev_cli_help_and_invalid_flag_exit_codes() -> None:
  out = io.StringIO()
  error = io.StringIO()
  assert dev.run_cli(["--help"], out_stream=out, error_stream=error) == 0
  assert "--no-open" in out.getvalue()
  assert error.getvalue() == ""

  bad_out = io.StringIO()
  bad_error = io.StringIO()
  assert dev.run_cli(["--unknown-flag"], out_stream=bad_out, error_stream=bad_error) == 2
  assert "--unknown-flag" in bad_error.getvalue()


def test_dev_cli_forwards_no_open_into_launcher(monkeypatch: pytest.MonkeyPatch) -> None:
  fake_config = processes.LauncherConfig(
    backend_bin="demo_bin",
    backend_port=3000,
    dev_auth_env="DEMO_DEV_TOKEN",
    frontend_dir="demo-ui",
    frontend_port=5173,
    ready_marker_prefix="Listening on",
  )
  recorded_calls: list[tuple[str, list[Server], bool | Callable[[str], bool]]] = []
  monkeypatch.setattr(_RecordingLauncher, "recorded", recorded_calls)
  monkeypatch.setattr(processes, "load_launcher_config", lambda: fake_config)
  monkeypatch.setattr(dev, "Launcher", _RecordingLauncher)

  assert dev.run_cli([]) == 0
  assert dev.run_cli(["--no-open"]) == 0

  assert len(recorded_calls) == 2
  assert recorded_calls[0][0] == "http://127.0.0.1:5173/"
  assert recorded_calls[0][2] is True
  assert len(recorded_calls[0][1]) == 2
  assert recorded_calls[1][2] is False
