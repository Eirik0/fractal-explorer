"""Shared logic for launching supervised dev servers."""

import dataclasses
import logging
import signal
import socket
import subprocess
import threading
import time
import urllib.parse
import webbrowser
from collections.abc import Callable

from tools.launcher import ansi_enabler, processes


STARTUP_TIMEOUT_SECONDS = 15.0
CONNECT_TIMEOUT_SECONDS = 0.25
POLL_INTERVAL_SECONDS = 0.05
OUTPUT_JOIN_TIMEOUT_SECONDS = 1.0
HTTPS_DEFAULT_PORT = 443
HTTP_DEFAULT_PORT = 80
ANSI_CSI_PREFIX = "\x1b["
WINDOWS_CTRL_C_EXIT_CODE = 0xC000013A
WINDOWS_CTRL_C_SIGNED_EXIT_CODE = -1073741510
POSIX_SIGINT_SHELL_EXIT_CODE = 128 + signal.SIGINT
INTERRUPT_EXIT_CODES = frozenset(
  {
    -signal.SIGINT,
    POSIX_SIGINT_SHELL_EXIT_CODE,
    WINDOWS_CTRL_C_EXIT_CODE,
    WINDOWS_CTRL_C_SIGNED_EXIT_CODE,
  }
)


@dataclasses.dataclass(frozen=True)
class Server:
  """A supervised server process, the URL it binds, and its stdout readiness marker."""

  name: str
  url: str
  start: Callable[[], subprocess.Popen[str]]
  ready_marker: str


def _strip_ansi_sgr(line: str) -> str:
  if ANSI_CSI_PREFIX not in line:
    return line
  out: list[str] = []
  idx = 0
  length = len(line)
  while idx < length:
    if line.startswith(ANSI_CSI_PREFIX, idx):
      end = idx + len(ANSI_CSI_PREFIX)
      while end < length and ((line[end].isascii() and line[end].isdigit()) or line[end] == ";"):
        end += 1
      if end < length and line[end] == "m":
        idx = end + 1
        continue
    out.append(line[idx])
    idx += 1
  return "".join(out)


class _ReadyMarkerWatcher:
  def __init__(self, marker: str) -> None:
    self._marker = marker
    self._ready = threading.Event()

  def on_line(self, line: str) -> None:
    if self._ready.is_set():
      return
    if self._marker in _strip_ansi_sgr(line):
      self._ready.set()

  def is_pending(self) -> bool:
    return not self._ready.is_set()


@dataclasses.dataclass(frozen=True)
class _RunningServer:
  server: Server
  process: subprocess.Popen[str]
  output_thread: threading.Thread
  ready_watcher: _ReadyMarkerWatcher


def parse_host_port(url: str) -> tuple[str, int]:
  """Extract the target hostname and TCP port from a URL."""
  parsed = urllib.parse.urlparse(url)
  host = parsed.hostname or "127.0.0.1"
  if parsed.port is not None:
    return host, parsed.port
  port = HTTPS_DEFAULT_PORT if parsed.scheme == "https" else HTTP_DEFAULT_PORT
  return host, port


def _is_port_accepting(host: str, port: int) -> bool:
  try:
    with socket.create_connection((host, port), timeout=CONNECT_TIMEOUT_SECONDS):
      return True
  except OSError:
    return False


def _check_ports_available(servers: list[Server], logger: logging.Logger) -> int | None:
  for server in servers:
    host, port = parse_host_port(server.url)
    if _is_port_accepting(host, port):
      logger.error(
        "Port %s:%d required by [%s] is already in use by another process.", host, port, server.name
      )
      return 1
  return None


def _check_premature_exit(
  running_servers: list[_RunningServer], logger: logging.Logger
) -> int | None:
  for entry in running_servers:
    exit_code = entry.process.poll()
    if exit_code is not None:
      logger.error("Server [%s] exited prematurely with code %d.", entry.server.name, exit_code)
      return exit_code or 1
  return None


def _probe_pending_servers(pending_servers: list[_RunningServer]) -> list[_RunningServer]:
  still_pending: list[_RunningServer] = []
  for entry in pending_servers:
    if entry.ready_watcher.is_pending():
      still_pending.append(entry)
      continue
    host, port = parse_host_port(entry.server.url)
    if not _is_port_accepting(host, port):
      still_pending.append(entry)
  return still_pending


def _wait_until_ready(running_servers: list[_RunningServer], logger: logging.Logger) -> int | None:
  """Poll until every supervised server announces readiness and accepts TCP connections."""
  pending_servers = list(running_servers)
  deadline = time.monotonic() + STARTUP_TIMEOUT_SECONDS
  while time.monotonic() < deadline:
    premature_code = _check_premature_exit(running_servers, logger)
    if premature_code is not None:
      return premature_code
    pending_servers = _probe_pending_servers(pending_servers)
    if not pending_servers:
      return _check_premature_exit(running_servers, logger)
    time.sleep(POLL_INTERVAL_SECONDS)

  formatted = ", ".join(f"{entry.server.name} ({entry.server.url})" for entry in pending_servers)
  logger.error("Timed out waiting for servers to become ready: %s", formatted)
  return 1


def _wait_for_first_exit(running_servers: list[_RunningServer]) -> int:
  """Block until any supervised server process terminates and return its normalized exit code."""
  while True:
    for entry in running_servers:
      exit_code = entry.process.poll()
      if exit_code is not None:
        return 0 if exit_code in INTERRUPT_EXIT_CODES else exit_code
    time.sleep(POLL_INTERVAL_SECONDS)


def _start_running_server(server: Server, logger: logging.Logger) -> _RunningServer:
  logger.info("Starting server [%s]...", server.name)
  process = server.start()
  ready_watcher = _ReadyMarkerWatcher(server.ready_marker)
  output_thread = threading.Thread(
    target=processes.stream_output,
    args=(server.name, process, ready_watcher.on_line),
    daemon=True,
  )
  output_thread.start()
  return _RunningServer(
    server=server, process=process, output_thread=output_thread, ready_watcher=ready_watcher
  )


def _shutdown_servers(running_servers: list[_RunningServer]) -> None:
  for entry in running_servers:
    processes.stop_process(entry.process)
  for entry in running_servers:
    entry.output_thread.join(timeout=OUTPUT_JOIN_TIMEOUT_SECONDS)


def _default_open_browser(url: str) -> bool:
  return webbrowser.open(url, new=2)


class Launcher:
  """Supervises server child processes and opens the target URL once ready."""

  url: str
  servers: list[Server]
  open_browser: Callable[[str], bool]

  def __init__(
    self,
    url: str,
    servers: list[Server],
    open_browser: Callable[[str], bool] = _default_open_browser,
  ) -> None:
    """Initialize the launcher."""
    self.url = url
    self.servers = servers
    self.open_browser = open_browser

  def start_servers_and_launch_browser(self) -> int:
    """Check ports, launch servers, wait for readiness, open the browser, and supervise."""
    logger = logging.getLogger(__name__)
    ansi_enabler.enable_on_win32()

    port_error = _check_ports_available(self.servers, logger)
    if port_error is not None:
      return port_error

    return_code = 0
    running_servers: list[_RunningServer] = []
    try:
      running_servers.extend(_start_running_server(server, logger) for server in self.servers)

      startup_error = _wait_until_ready(running_servers, logger)
      if startup_error is not None:
        return_code = startup_error
      else:
        logger.info("Opening browser at %s", self.url)
        if not self.open_browser(self.url):
          logger.warning("Failed to open browser.")
        return_code = _wait_for_first_exit(running_servers)
    except KeyboardInterrupt:
      logger.info("Stopping servers...")
      return_code = 0
    finally:
      _shutdown_servers(running_servers)

    return return_code
