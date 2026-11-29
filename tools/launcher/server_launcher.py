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


def _wait_until_ready(running_servers: list[_RunningServer], logger: logging.Logger) -> int | None:
  """Poll until every server's TCP port accepts connections or startup fails."""
  pending_endpoints = [parse_host_port(entry.server.url) for entry in running_servers]
  deadline = time.monotonic() + STARTUP_TIMEOUT_SECONDS
  while time.monotonic() < deadline:
    premature_code = _check_premature_exit(running_servers, logger)
    if premature_code is not None:
      return premature_code
    pending_endpoints = _probe_pending_endpoints(pending_endpoints)
    if not pending_endpoints:
      return None
    time.sleep(POLL_INTERVAL_SECONDS)
  formatted = ", ".join(f"{host}:{port}" for host, port in pending_endpoints)
  logger.error("Timed out waiting for servers to accept connections: %s", formatted)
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
  output_thread = threading.Thread(target=processes.stream_output, args=(server.name, process), daemon=True)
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
    """Launch the servers, wait for TCP readiness, open the browser, and supervise lifecycle."""
    logger = logging.getLogger(__name__)
    ansi_enabler.enable_on_win32()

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
