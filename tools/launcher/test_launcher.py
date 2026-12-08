"""Unit tests for the tools.launcher process supervisor package."""

import ctypes
import io
import signal
import subprocess
import unittest
from pathlib import Path
from typing import cast
from unittest.mock import MagicMock, patch

from tools.launcher import ansi_enabler, processes, server_launcher
from tools.launcher.server_launcher import Launcher, Server, parse_host_port


def _make_fake_process(poll_values: list[int | None], lines: list[str] | None = None) -> subprocess.Popen[str]:
  proc = MagicMock(spec=subprocess.Popen)
  proc.poll.side_effect = poll_values
  proc.stdout = io.StringIO("".join(lines or []))
  return cast("subprocess.Popen[str]", proc)


class TestLauncher(unittest.TestCase):
  def test_parse_host_port_defaults_and_explicit_ports(self) -> None:
    self.assertEqual(parse_host_port("http://127.0.0.1:3000"), ("127.0.0.1", 3000))
    self.assertEqual(parse_host_port("http://127.0.0.1/"), ("127.0.0.1", 80))
    self.assertEqual(parse_host_port("https://example.com/app"), ("example.com", 443))

  def test_stream_output_prefixes_lines_and_closes_pipe(self) -> None:
    pipe = io.StringIO("ready\nlistening\n")
    proc = MagicMock(spec=subprocess.Popen)
    proc.stdout = pipe
    captured = io.StringIO()

    with patch("sys.stdout", captured):
      processes.stream_output("backend", cast("subprocess.Popen[str]", proc))

    self.assertTrue(pipe.closed)
    self.assertEqual(captured.getvalue(), "backend: ready\nbackend: listening\n")

  def test_stop_process_graceful_and_timeout_kill(self) -> None:
    already_done = _make_fake_process([0])
    processes.stop_process(already_done)
    cast("MagicMock", already_done).terminate.assert_not_called()

    graceful = _make_fake_process([None])
    processes.stop_process(graceful)
    cast("MagicMock", graceful).terminate.assert_called_once()
    cast("MagicMock", graceful).kill.assert_not_called()

    hung = _make_fake_process([None])
    cast("MagicMock", hung).wait.side_effect = [subprocess.TimeoutExpired(cmd="srv", timeout=5), 0]
    processes.stop_process(hung)
    cast("MagicMock", hung).terminate.assert_called_once()
    cast("MagicMock", hung).kill.assert_called_once()

  def test_launcher_rejects_already_occupied_foreign_port_before_spawning(self) -> None:
    started: list[str] = []
    opened: list[str] = []

    def fake_start() -> subprocess.Popen[str]:
      started.append("spawned")
      return _make_fake_process([0])

    srv = Server("rust", "http://127.0.0.1:3000", fake_start, ready_marker="Listening on http://127.0.0.1:3000/")
    launcher = Launcher("http://127.0.0.1:5173/", [srv], open_browser=lambda url: opened.append(url) is None)

    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.socket, "create_connection", return_value=io.BytesIO()),
      self.assertLogs(server_launcher.__name__, level="ERROR") as logs,
    ):
      code = launcher.start_servers_and_launch_browser()

    self.assertEqual(code, 1)
    self.assertEqual(started, [])
    self.assertEqual(opened, [])
    self.assertTrue(any("already in use by another process" in msg for msg in logs.output))

  def test_launcher_ignores_foreign_port_listener_until_child_emits_ready_marker(self) -> None:
    # Pre-flight sees port free, then a foreign process grabs the port while our child is still starting up (poll -> None)
    # and never emits its ready marker before exiting with code 1.
    proc = _make_fake_process([None, None, 1, 1], ["Error: address in use\n"])
    opened: list[str] = []
    srv = Server(
      "rust",
      "http://127.0.0.1:3000",
      lambda: proc,
      ready_marker="Listening on http://127.0.0.1:3000/",
    )
    launcher = Launcher("http://127.0.0.1:5173/", [srv], open_browser=lambda url: opened.append(url) is None)

    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.time, "sleep"),
      patch.object(
        server_launcher.socket,
        "create_connection",
        side_effect=[OSError("free"), io.BytesIO(), io.BytesIO()],
      ) as connect_mock,
      patch("sys.stdout", io.StringIO()),
    ):
      code = launcher.start_servers_and_launch_browser()

    self.assertEqual(code, 1)
    self.assertEqual(opened, [])
    self.assertEqual(connect_mock.call_count, 1)

  def test_launcher_strips_ansi_for_ready_marker_and_normalizes_sigint_exit(self) -> None:
    proc = MagicMock(spec=subprocess.Popen)
    opened: list[str] = []
    proc.poll.side_effect = lambda: -signal.SIGINT if opened else None
    proc.stdout = io.StringIO("  Local:   http://127.0.0.1:\x1b[1m5173\x1b[22m/\n")
    srv = Server(
      "vite",
      "http://127.0.0.1:5173/",
      lambda: cast("subprocess.Popen[str]", proc),
      ready_marker="http://127.0.0.1:5173/",
    )
    launcher = Launcher("http://127.0.0.1:5173/", [srv], open_browser=lambda url: opened.append(url) is None)

    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.socket, "create_connection", side_effect=[OSError("free"), io.BytesIO()]),
      patch("sys.stdout", io.StringIO()),
    ):
      code = launcher.start_servers_and_launch_browser()

    self.assertEqual(code, 0)
    self.assertEqual(opened, ["http://127.0.0.1:5173/"])

  def test_launcher_handles_premature_zero_exit_and_readiness_timeout(self) -> None:
    zero_srv = Server(
      "rust",
      "http://127.0.0.1:3000",
      lambda: _make_fake_process([0, 0]),
      ready_marker="Listening on http://127.0.0.1:3000/",
    )
    zero_launcher = Launcher("http://127.0.0.1:3000", [zero_srv], open_browser=lambda _url: True)
    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.socket, "create_connection", side_effect=OSError("free")),
      patch("sys.stdout", io.StringIO()),
    ):
      self.assertEqual(zero_launcher.start_servers_and_launch_browser(), 1)

    slow_srv = Server(
      "rust",
      "http://127.0.0.1:3000",
      lambda: _make_fake_process([None, None, 0], ["booting...\n"]),
      ready_marker="Listening on http://127.0.0.1:3000/",
    )
    slow_launcher = Launcher("http://127.0.0.1:3000", [slow_srv], open_browser=lambda _url: True)
    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.time, "monotonic", side_effect=[0.0, 1.0, 20.0]),
      patch.object(server_launcher.time, "sleep"),
      patch.object(server_launcher.socket, "create_connection", side_effect=OSError("refused")),
      patch("sys.stdout", io.StringIO()),
      self.assertLogs(server_launcher.__name__, level="ERROR") as logs,
    ):
      self.assertEqual(slow_launcher.start_servers_and_launch_browser(), 1)
    self.assertTrue(any("Timed out waiting for servers to become ready" in msg for msg in logs.output))

  def test_launcher_skips_browser_on_startup_failure(self) -> None:
    proc = _make_fake_process([3, 3], ["panic: bind failed\n"])
    opened: list[str] = []
    srv = Server(
      "rust",
      "http://127.0.0.1:3000",
      lambda: proc,
      ready_marker="Listening on http://127.0.0.1:3000/",
    )
    launcher = Launcher("http://127.0.0.1:3000", [srv], open_browser=lambda url: opened.append(url) is None)
    captured = io.StringIO()

    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.socket, "create_connection", side_effect=OSError("free")),
      patch("sys.stdout", captured),
    ):
      code = launcher.start_servers_and_launch_browser()

    self.assertEqual(code, 3)
    self.assertEqual(opened, [])
    self.assertIn("panic: bind failed", captured.getvalue())

  def test_ansi_enabler_noop_off_win32_and_sets_flag_on_win32(self) -> None:
    with patch.object(ansi_enabler.sys, "platform", "linux"):
      ansi_enabler.enable_on_win32()

    fake_kernel32 = MagicMock()
    fake_kernel32.GetStdHandle.return_value = 99

    def fake_get_mode(_handle: int, mode_ptr: object) -> int:
      ctypes.cast(cast("int", mode_ptr), ctypes.POINTER(ctypes.c_uint32)).contents.value = 1
      return 1

    fake_kernel32.GetConsoleMode.side_effect = fake_get_mode
    fake_windll = MagicMock(kernel32=fake_kernel32)

    with (
      patch.object(ansi_enabler.sys, "platform", "win32"),
      patch.object(ansi_enabler.ctypes, "windll", fake_windll, create=True),
    ):
      ansi_enabler.enable_on_win32()

    fake_kernel32.SetConsoleMode.assert_called_once_with(99, 1 | ansi_enabler.ENABLE_VIRTUAL_TERMINAL_PROCESSING)

  def test_processes_start_dev_with_port_no_open_and_shared_dev_token(self) -> None:
    with patch.object(processes.subprocess, "Popen") as popen_mock:
      processes.start_fractal_explorer_dev("secret-dev-token")
      dev_cmd = popen_mock.call_args.args[0]
      dev_env = popen_mock.call_args.kwargs["env"]
      self.assertEqual(Path(dev_cmd[0]).parent, processes.REPO_ROOT / "target" / "debug")
      self.assertEqual(dev_cmd[1:], ["--port", "3000", "--no-open"])
      self.assertEqual(dev_env[processes.DEV_AUTH_ENV_VAR], "secret-dev-token")
      self.assertEqual(popen_mock.call_args.kwargs["cwd"], processes.REPO_ROOT)

      processes.start_vite_server("secret-dev-token")
      vite_env = popen_mock.call_args.kwargs["env"]
      self.assertEqual(vite_env[processes.DEV_AUTH_ENV_VAR], "secret-dev-token")
      self.assertEqual(popen_mock.call_args.kwargs["cwd"], processes.REPO_ROOT)
