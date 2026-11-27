"""Shared logic for launching servers."""

import dataclasses
import logging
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
HTTPS_DEFAULT_PORT = 443
HTTP_DEFAULT_PORT = 80


@dataclasses.dataclass(frozen=True)
class Server:
  """A supervised server process and the URL it binds."""

  name: str
  url: str
  start: Callable[[], subprocess.Popen[str]]


def _parse_host_port(url: str) -> tuple[str, int]:
  """Extract the target hostname and TCP port from a URL."""
  parsed = urllib.parse.urlparse(url)
  host = parsed.hostname or "127.0.0.1"
  if parsed.port is not None:
    return host, parsed.port
  port = HTTPS_DEFAULT_PORT if parsed.scheme == "https" else HTTP_DEFAULT_PORT
  return host, port


def _wait_until_ready(
  servers: list[Server],
  server_processes: list[subprocess.Popen[str]],
  logger: logging.Logger,
) -> int | None:
  """Poll until every server's TCP port accepts connections or startup fails."""
  pending_endpoints = [_parse_host_port(server.url) for server in servers]
  deadline = time.monotonic() + STARTUP_TIMEOUT_SECONDS
  while time.monotonic() < deadline:
    for server_process in server_processes:
      exit_code = server_process.poll()
      if exit_code is not None:
        logger.error("Server exited prematurely with code %d.", exit_code)
        return exit_code or 1
    still_pending: list[tuple[str, int]] = []
    for host, port in pending_endpoints:
      try:
        with socket.create_connection((host, port), timeout=CONNECT_TIMEOUT_SECONDS):
          pass
      except OSError:
        still_pending.append((host, port))
    if not still_pending:
      return None
    pending_endpoints = still_pending
    time.sleep(POLL_INTERVAL_SECONDS)
  formatted = ", ".join(f"{host}:{port}" for host, port in pending_endpoints)
  logger.error("Timed out waiting for servers to accept connections: %s", formatted)
  return 1


def _wait_for_first_exit(server_processes: list[subprocess.Popen[str]]) -> int:
  """Block until any supervised server process terminates and return its exit code."""
  while True:
    for server_process in server_processes:
      exit_code = server_process.poll()
      if exit_code is not None:
        return exit_code
    time.sleep(POLL_INTERVAL_SECONDS)


class Launcher:
  """Supervises server child processes and opens the target URL once ready."""

  url: str
  servers: list[Server]

  def __init__(self, url: str, servers: list[Server]) -> None:
    """Initialize the launcher."""
    self.url = url
    self.servers = servers

  def start_servers_and_launch_browser(self) -> int:
    """Launch the servers, wait for TCP readiness, open the browser, and supervise lifecycle."""
    logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")
    logger = logging.getLogger(__name__)

    ansi_enabler.enable_on_win32()

    return_code = 0
    server_processes: list[subprocess.Popen[str]] = []
    try:
      for server in self.servers:
        logger.info("Starting server [%s]...", server.name)
        server_process = server.start()
        server_processes.append(server_process)
        threading.Thread(target=processes.stream_output, args=(server.name, server_process), daemon=True).start()

      startup_error = _wait_until_ready(self.servers, server_processes, logger)
      if startup_error is not None:
        return_code = startup_error
      else:
        logger.info("Opening browser at %s", self.url)
        if not webbrowser.open(self.url, new=2):
          logger.warning("Failed to open browser.")
        return_code = _wait_for_first_exit(server_processes)
    except KeyboardInterrupt:
      logger.info("Stopping servers...")
      return_code = 0
    finally:
      for server_process in server_processes:
        processes.stop_process(server_process)

    return return_code
