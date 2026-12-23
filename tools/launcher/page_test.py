"""Unit tests for tools.launcher.page."""

import io

import pytest

from tools.launcher import page, processes
from tools.launcher.server_launcher import Server


@pytest.mark.live_repo
def test_page_cli_help_usage_and_preview_vs_dev_launch(monkeypatch: pytest.MonkeyPatch) -> None:
  out = io.StringIO()
  error = io.StringIO()
  assert page.run_cli(["--help"], out_stream=out, error_stream=error) == 0
  assert "--dev" in out.getvalue()
  assert "--no-open" in out.getvalue()
  assert "--no-coi" in out.getvalue()

  bad_error = io.StringIO()
  assert page.run_cli(["--unknown"], out_stream=io.StringIO(), error_stream=bad_error) == 2
  assert "unrecognized arguments" in bad_error.getvalue()

  captured: list[tuple[str, list[Server], bool]] = []

  class _FakeLauncher:
    def __init__(self, url: str, servers: list[Server], *, open_browser: bool = True) -> None:
      captured.append((url, servers, open_browser))

    def start_servers_and_launch_browser(self) -> int:
      return 0

  monkeypatch.setattr(page, "Launcher", _FakeLauncher)
  config = processes.load_launcher_config()

  assert page.run_cli(["--no-open"]) == 0
  preview_url, preview_servers, preview_open = captured[0]
  assert preview_url == f"http://127.0.0.1:{config.page_preview_port}/"
  assert preview_open is False
  assert len(preview_servers) == 1
  assert preview_servers[0].name == "vite_preview"

  assert page.run_cli(["--dev"]) == 0
  dev_url, dev_servers, dev_open = captured[1]
  assert dev_url == f"http://127.0.0.1:{config.page_dev_port}/"
  assert dev_open is True
  assert len(dev_servers) == 1
  assert dev_servers[0].name == "vite_page_dev"

  started_flags: list[tuple[bool, bool]] = []

  def fake_start_page(
    *,
    preview: bool,
    no_coi: bool = False,
    config: processes.LauncherConfig | None = None,
  ) -> object:
    assert config is not None
    started_flags.append((preview, no_coi))
    return object()

  monkeypatch.setattr(processes, "start_vite_page_server", fake_start_page)
  assert page.run_cli(["--no-open", "--no-coi"]) == 0
  _, no_coi_servers, _ = captured[2]
  no_coi_servers[0].start()
  assert started_flags == [(True, True)]
