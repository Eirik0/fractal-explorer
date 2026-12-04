"""Shared logic for launching servers."""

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
LISTENING_LINE_PREFIX = "Listening on "
HTTPS_DEFAULT_PORT = 443
HTTP_DEFAULT_PORT = 80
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
  """A supervised server process and the URL it binds."""

  name: str
  url: str
  start: Callable[[], subprocess.Popen[str]]


class _LaunchUrlCapture:
  def __init__(self, url_prefix: str) -> None:
    self._url_prefix = url_prefix
    self.url: str | None = None
    self._ready = threading.Event()

  def on_line(self, line: str) -> None:
    if self._ready.is_set():
      return
    stripped = line.strip()
    candidate = stripped.removeprefix(LISTENING_LINE_PREFIX)
    if candidate != stripped and candidate.startswith(self._url_prefix):
      self.url = candidate
      self._ready.set()

  def is_pending(self) -> bool:
    return not self._ready.is_set()


def _redact_url_query(url: str) -> str:
  parsed = urllib.parse.urlsplit(url)
  if not parsed.query:
    return url
  return urllib.parse.urlunsplit((parsed.scheme, parsed.netloc, parsed.path, "<redacted>", parsed.fragment))


@dataclasses.dataclass(frozen=True)
class _RunningServer:
  server: Server
  process: subprocess.Popen[str]
  output_thread: threading.Thread


def parse_host_port(url: str) -> tuple[str, int]:
  """Extract the target hostname and TCP port from a URL."""
  parsed = urllib.parse.urlparse(url)
  host = parsed.hostname or "127.0.0.1"
  if parsed.port is not None:
    return host, parsed.port
  port = HTTPS_DEFAULT_PORT if parsed.scheme == "https" else HTTP_DEFAULT_PORT
  return host, port


def _check_premature_exit(running_servers: list[_RunningServer], logger: logging.Logger) -> int | None:
  for entry in running_servers:
    exit_code = entry.process.poll()
    if exit_code is not None:
      logger.error("Server [%s] exited prematurely with code %d.", entry.server.name, exit_code)
      return exit_code or 1
  return None


def _probe_pending_endpoints(endpoints: list[tuple[str, int]]) -> list[tuple[str, int]]:
  still_pending: list[tuple[str, int]] = []
  for host, port in endpoints:
    try:
      with socket.create_connection((host, port), timeout=CONNECT_TIMEOUT_SECONDS):
        pass
    except OSError:
      still_pending.append((host, port))
  return still_pending


def _wait_until_ready(
  running_servers: list[_RunningServer],
  launch_capture: _LaunchUrlCapture | None,
  logger: logging.Logger,
) -> int | None:
  """Poll until every server's TCP port accepts connections and any launch URL is ready."""
  pending_endpoints = [parse_host_port(entry.server.url) for entry in running_servers]
  deadline = time.monotonic() + STARTUP_TIMEOUT_SECONDS
  while time.monotonic() < deadline:
    premature_code = _check_premature_exit(running_servers, logger)
    if premature_code is not None:
      return premature_code
    pending_endpoints = _probe_pending_endpoints(pending_endpoints)
    if not pending_endpoints and (launch_capture is None or not launch_capture.is_pending()):
      return None
    time.sleep(POLL_INTERVAL_SECONDS)
  if pending_endpoints:
    formatted = ", ".join(f"{host}:{port}" for host, port in pending_endpoints)
    logger.error("Timed out waiting for servers to accept connections: %s", formatted)
  else:
    logger.error("Timed out waiting for server launch URL.")
  return 1


def _wait_for_first_exit(running_servers: list[_RunningServer]) -> int:
  """Block until any supervised server process terminates and return its normalized exit code."""
  while True:
    for entry in running_servers:
      exit_code = entry.process.poll()
      if exit_code is not None:
        return 0 if exit_code in INTERRUPT_EXIT_CODES else exit_code
    time.sleep(POLL_INTERVAL_SECONDS)


def _start_running_server(
  server: Server,
  launch_capture: _LaunchUrlCapture | None,
  logger: logging.Logger,
) -> _RunningServer:
  logger.info("Starting server [%s]...", server.name)
  process = server.start()
  on_line = launch_capture.on_line if launch_capture is not None else None
  output_thread = threading.Thread(target=processes.stream_output, args=(server.name, process, on_line), daemon=True)
  output_thread.start()
  return _RunningServer(server=server, process=process, output_thread=output_thread)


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
  launch_url_prefix: str | None

  def __init__(
    self,
    url: str,
    servers: list[Server],
    open_browser: Callable[[str], bool] = _default_open_browser,
    launch_url_prefix: str | None = None,
  ) -> None:
    """Initialize the launcher."""
    self.url = url
    self.servers = servers
    self.open_browser = open_browser
    self.launch_url_prefix = launch_url_prefix

  def start_servers_and_launch_browser(self) -> int:
    """Launch the servers, wait for TCP readiness, open the browser, and supervise lifecycle."""
    logger = logging.getLogger(__name__)
    ansi_enabler.enable_on_win32()

    return_code = 0
    running_servers: list[_RunningServer] = []
    launch_capture = _LaunchUrlCapture(self.launch_url_prefix) if self.launch_url_prefix is not None else None
    try:
      running_servers.extend(_start_running_server(server, launch_capture, logger) for server in self.servers)

      startup_error = _wait_until_ready(running_servers, launch_capture, logger)
      if startup_error is not None:
        return_code = startup_error
      else:
        target_url = (launch_capture.url if launch_capture is not None else None) or self.url
        logger.info("Opening browser at %s", _redact_url_query(target_url))
        if not self.open_browser(target_url):
          logger.warning("Failed to open browser.")
        return_code = _wait_for_first_exit(running_servers)
    except KeyboardInterrupt:
      logger.info("Stopping servers...")
      return_code = 0
    finally:
      _shutdown_servers(running_servers)

    return return_code
