"""Unit tests for the tools.launcher process supervisor package."""

import ctypes
import io
import signal
import subprocess
import unittest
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

  def test_launcher_handles_premature_zero_exit_and_readiness_timeout(self) -> None:
    zero_srv = Server("rust", "http://127.0.0.1:3000", lambda: _make_fake_process([0, 0]))
    zero_launcher = Launcher("http://127.0.0.1:3000", [zero_srv], open_browser=lambda _url: True)
    with patch.object(ansi_enabler, "enable_on_win32"), patch("sys.stdout", io.StringIO()):
      self.assertEqual(zero_launcher.start_servers_and_launch_browser(), 1)

    slow_srv = Server("rust", "http://127.0.0.1:3000", lambda: _make_fake_process([None, None, 0]))
    slow_launcher = Launcher("http://127.0.0.1:3000", [slow_srv], open_browser=lambda _url: True)
    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.time, "monotonic", side_effect=[0.0, 1.0, 20.0]),
      patch.object(server_launcher.time, "sleep"),
      patch.object(server_launcher.socket, "create_connection", side_effect=OSError("refused")),
      patch("sys.stdout", io.StringIO()),
    ):
      self.assertEqual(slow_launcher.start_servers_and_launch_browser(), 1)

  def test_launcher_normalizes_console_sigint_child_exit_and_cleans_up(self) -> None:
    proc = _make_fake_process([None, -signal.SIGINT, -signal.SIGINT], ["booted\n"])
    opened: list[str] = []
    srv = Server("rust", "http://127.0.0.1:3000", lambda: proc)
    launcher = Launcher("http://127.0.0.1:3000", [srv], open_browser=lambda url: opened.append(url) is None)

    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.socket, "create_connection", return_value=io.BytesIO()),
      patch("sys.stdout", io.StringIO()),
    ):
      code = launcher.start_servers_and_launch_browser()

    self.assertEqual(code, 0)
    self.assertEqual(opened, ["http://127.0.0.1:3000"])

  def test_launcher_skips_browser_on_startup_failure(self) -> None:
    proc = _make_fake_process([3, 3], ["panic: bind failed\n"])
    opened: list[str] = []
    srv = Server("rust", "http://127.0.0.1:3000", lambda: proc)
    launcher = Launcher("http://127.0.0.1:3000", [srv], open_browser=lambda url: opened.append(url) is None)
    captured = io.StringIO()

    with patch.object(ansi_enabler, "enable_on_win32"), patch("sys.stdout", captured):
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

  def test_launcher_captures_launch_url_and_redacts_token_query(self) -> None:
    launch_url = "http://127.0.0.1:3000/launch?token=abcdef0123456789"
    opened: list[str] = []
    proc = MagicMock(spec=subprocess.Popen)
    proc.poll.side_effect = lambda: -signal.SIGINT if opened else None
    proc.stdout = io.StringIO(f"Listening on {launch_url}\n")
    srv = Server("rust", "http://127.0.0.1:3000", lambda: cast("subprocess.Popen[str]", proc))
    launcher = Launcher(
      "http://127.0.0.1:3000",
      [srv],
      open_browser=lambda url: opened.append(url) is None,
      launch_url_prefix="http://127.0.0.1:3000/launch?token=",
    )

    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.socket, "create_connection", return_value=io.BytesIO()),
      patch("sys.stdout", io.StringIO()),
      self.assertLogs(server_launcher.__name__, level="INFO") as logs,
    ):
      code = launcher.start_servers_and_launch_browser()

    self.assertEqual(code, 0)
    self.assertEqual(opened, [launch_url])
    self.assertTrue(any("http://127.0.0.1:3000/launch?<redacted>" in msg for msg in logs.output))
    self.assertFalse(any("abcdef0123456789" in msg for msg in logs.output))

  def test_launcher_times_out_when_launch_url_is_never_printed(self) -> None:
    proc = _make_fake_process([None, None, 0], ["booting without launch url\n"])
    opened: list[str] = []
    srv = Server("rust", "http://127.0.0.1:3000", lambda: proc)
    launcher = Launcher(
      "http://127.0.0.1:3000",
      [srv],
      open_browser=lambda url: opened.append(url) is None,
      launch_url_prefix="http://127.0.0.1:3000/launch?token=",
    )

    with (
      patch.object(ansi_enabler, "enable_on_win32"),
      patch.object(server_launcher.time, "monotonic", side_effect=[0.0, 1.0, 20.0]),
      patch.object(server_launcher.time, "sleep"),
      patch.object(server_launcher.socket, "create_connection", return_value=io.BytesIO()),
      patch("sys.stdout", io.StringIO()),
      self.assertLogs(server_launcher.__name__, level="ERROR") as logs,
    ):
      code = launcher.start_servers_and_launch_browser()

    self.assertEqual(code, 1)
    self.assertEqual(opened, [])
    self.assertTrue(any("Timed out waiting for server launch URL." in msg for msg in logs.output))

  def test_processes_pass_dev_token_only_to_dev_and_vite_processes(self) -> None:
    with patch.object(processes.subprocess, "Popen") as popen_mock:
      processes.start_fractal_explorer_dev("secret-dev-token")
      dev_env = popen_mock.call_args.kwargs["env"]
      self.assertEqual(dev_env[processes.DEV_AUTH_ENV_VAR], "secret-dev-token")

      processes.start_vite_server("secret-dev-token")
      vite_env = popen_mock.call_args.kwargs["env"]
      self.assertEqual(vite_env[processes.DEV_AUTH_ENV_VAR], "secret-dev-token")

      processes.start_fractal_explorer_release()
      self.assertIsNone(popen_mock.call_args.kwargs["env"])
