"""Unit tests for tools.launcher.server_launcher."""

import io
import logging
import signal
import subprocess
from collections.abc import Callable
from typing import cast

import pytest

from tools.launcher import ansi_enabler, server_launcher
from tools.launcher.server_launcher import Launcher, Server, parse_host_port


class _FakeProcess:
  stdout: io.StringIO
  _poll_fn: Callable[[], int | None]

  def __init__(
    self, poll_values: list[int | None] | Callable[[], int | None], lines: list[str] | None = None
  ) -> None:
    self.stdout = io.StringIO("".join(lines or []))
    if callable(poll_values):
      self._poll_fn = poll_values
    else:
      items = list(poll_values)
      self._poll_fn = lambda: items.pop(0) if len(items) > 1 else items[0]

  def poll(self) -> int | None:
    return self._poll_fn()

  def terminate(self) -> None:
    return

  def kill(self) -> None:
    return

  def wait(self, timeout: float | None = None) -> int:
    _ = timeout
    return 0


def _make_process(
  poll_values: list[int | None] | Callable[[], int | None],
  lines: list[str] | None = None,
) -> subprocess.Popen[str]:
  return cast("subprocess.Popen[str]", cast("object", _FakeProcess(poll_values, lines)))


def test_parse_host_port_defaults_and_explicit_ports() -> None:
  assert parse_host_port("http://127.0.0.1:3000") == ("127.0.0.1", 3000)
  assert parse_host_port("http://127.0.0.1/") == ("127.0.0.1", 80)
  assert parse_host_port("https://example.com/app") == ("example.com", 443)


def _no_win32_ansi(**_kwargs: object) -> bool:
  return False


def _no_sleep(_seconds: float) -> None:
  return None


def _open_conn(*_args: object, **_kwargs: object) -> io.BytesIO:
  return io.BytesIO()


def test_launcher_rejects_occupied_foreign_port_before_spawning(
  monkeypatch: pytest.MonkeyPatch,
  caplog: pytest.LogCaptureFixture,
) -> None:
  started: list[str] = []
  opened: list[str] = []

  def fake_start() -> subprocess.Popen[str]:
    started.append("spawned")
    return _make_process([0])

  server = Server(
    "rust", "http://127.0.0.1:3000", fake_start, ready_marker="Listening on http://127.0.0.1:3000/"
  )
  launcher = Launcher(
    "http://127.0.0.1:5173/", [server], open_browser=lambda url: (opened.append(url), True)[1]
  )

  monkeypatch.setattr(ansi_enabler, "enable_on_win32", _no_win32_ansi)
  monkeypatch.setattr(server_launcher.socket, "create_connection", _open_conn)

  with caplog.at_level(logging.ERROR, logger=server_launcher.__name__):
    code = launcher.start_servers_and_launch_browser()

  assert code == 1
  assert started == []
  assert opened == []
  assert "already in use by another process" in caplog.text


def test_launcher_ignores_foreign_listener_until_child_emits_ready_marker(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  process = _make_process([None, None, 1, 1], ["Error: address in use\n"])
  opened: list[str] = []
  server = Server(
    "rust",
    "http://127.0.0.1:3000",
    lambda: process,
    ready_marker="Listening on http://127.0.0.1:3000/",
  )
  launcher = Launcher(
    "http://127.0.0.1:5173/", [server], open_browser=lambda url: (opened.append(url), True)[1]
  )

  connect_calls = 0

  def fake_connect(*_a: object, **_kw: object) -> io.BytesIO:
    nonlocal connect_calls
    connect_calls += 1
    if connect_calls == 1:
      message = "free"
      raise OSError(message)
    return io.BytesIO()

  monkeypatch.setattr(ansi_enabler, "enable_on_win32", _no_win32_ansi)
  monkeypatch.setattr(server_launcher.time, "sleep", _no_sleep)
  monkeypatch.setattr(server_launcher.socket, "create_connection", fake_connect)
  monkeypatch.setattr(server_launcher.processes.sys, "stdout", io.StringIO())

  assert launcher.start_servers_and_launch_browser() == 1
  assert opened == []
  assert connect_calls == 1


def test_launcher_strips_ansi_for_ready_marker_and_normalizes_sigint_exit(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  opened: list[str] = []
  process = _make_process(
    lambda: -signal.SIGINT if opened else None,
    ["\x1b[2K\x1b[1G  Local:   http://127.0.0.1:\x1b[1m5173\x1b[22m/\x1b[?25h\n"],
  )
  server = Server(
    "vite", "http://127.0.0.1:5173/", lambda: process, ready_marker="http://127.0.0.1:5173/"
  )
  launcher = Launcher(
    "http://127.0.0.1:5173/", [server], open_browser=lambda url: (opened.append(url), True)[1]
  )

  attempts = 0

  def fake_connect(*_a: object, **_kw: object) -> io.BytesIO:
    nonlocal attempts
    attempts += 1
    if attempts == 1:
      message = "free"
      raise OSError(message)
    return io.BytesIO()

  monkeypatch.setattr(ansi_enabler, "enable_on_win32", _no_win32_ansi)
  monkeypatch.setattr(server_launcher.socket, "create_connection", fake_connect)
  monkeypatch.setattr(server_launcher.processes.sys, "stdout", io.StringIO())

  assert launcher.start_servers_and_launch_browser() == 0
  assert opened == ["http://127.0.0.1:5173/"]


def test_launcher_skips_browser_open_when_disabled(
  monkeypatch: pytest.MonkeyPatch,
  caplog: pytest.LogCaptureFixture,
) -> None:
  opened: list[str] = []
  attempts = 0
  post_ready_polls = 0

  def poll_after_ready() -> int | None:
    nonlocal post_ready_polls
    if attempts < 2:
      return None
    post_ready_polls += 1
    return -signal.SIGINT if post_ready_polls >= 2 else None

  process = _make_process(poll_after_ready, ["  Local:   http://127.0.0.1:5173/\n"])
  server = Server(
    "vite", "http://127.0.0.1:5173/", lambda: process, ready_marker="http://127.0.0.1:5173/"
  )
  launcher = Launcher("http://127.0.0.1:5173/", [server], open_browser=False)

  def fake_connect(*_a: object, **_kw: object) -> io.BytesIO:
    nonlocal attempts
    attempts += 1
    if attempts == 1:
      message = "free"
      raise OSError(message)
    return io.BytesIO()

  def fake_open(url: str, **_kw: object) -> bool:
    opened.append(url)
    return True

  monkeypatch.setattr(ansi_enabler, "enable_on_win32", _no_win32_ansi)
  monkeypatch.setattr(server_launcher.socket, "create_connection", fake_connect)
  monkeypatch.setattr(server_launcher.processes.sys, "stdout", io.StringIO())
  monkeypatch.setattr(server_launcher.webbrowser, "open", fake_open)

  with caplog.at_level(logging.INFO, logger=server_launcher.__name__):
    assert launcher.start_servers_and_launch_browser() == 0
  assert opened == []
  assert "Opening browser" not in caplog.text


def test_launcher_handles_premature_exit_timeout_and_startup_failure(
  monkeypatch: pytest.MonkeyPatch,
  caplog: pytest.LogCaptureFixture,
) -> None:
  def always_refused(*_a: object, **_kw: object) -> io.BytesIO:
    message = "refused"
    raise OSError(message)

  monkeypatch.setattr(ansi_enabler, "enable_on_win32", _no_win32_ansi)
  monkeypatch.setattr(server_launcher.socket, "create_connection", always_refused)
  monkeypatch.setattr(server_launcher.time, "sleep", _no_sleep)

  zero_server = Server(
    "rust", "http://127.0.0.1:3000", lambda: _make_process([0, 0]), ready_marker="ready"
  )
  monkeypatch.setattr(server_launcher.processes.sys, "stdout", io.StringIO())
  assert (
    Launcher(
      "http://127.0.0.1:3000", [zero_server], open_browser=lambda _u: True
    ).start_servers_and_launch_browser()
    == 1
  )

  captured = io.StringIO()
  monkeypatch.setattr(server_launcher.processes.sys, "stdout", captured)
  crash_server = Server(
    "rust",
    "http://127.0.0.1:3000",
    lambda: _make_process([3, 3], ["panic: bind failed\n"]),
    ready_marker="ok",
  )
  assert (
    Launcher(
      "http://127.0.0.1:3000", [crash_server], open_browser=lambda _u: True
    ).start_servers_and_launch_browser()
    == 3
  )
  assert "panic: bind failed" in captured.getvalue()

  ticks = iter([0.0, 1.0, 20.0])
  monkeypatch.setattr(server_launcher.time, "monotonic", lambda: next(ticks))
  slow_server = Server(
    "rust",
    "http://127.0.0.1:3000",
    lambda: _make_process([None, None, 0], ["booting...\n"]),
    ready_marker="ok",
  )
  with caplog.at_level(logging.ERROR, logger=server_launcher.__name__):
    assert (
      Launcher(
        "http://127.0.0.1:3000", [slow_server], open_browser=lambda _u: True
      ).start_servers_and_launch_browser()
      == 1
    )
  assert "Timed out waiting for servers to become ready" in caplog.text
