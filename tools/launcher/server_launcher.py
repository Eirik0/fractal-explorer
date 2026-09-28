"""Shared logic for launching servers."""

import dataclasses
import logging
import subprocess
import sys
import threading
import time
import webbrowser
from collections.abc import Callable

from tools.launcher import ansi_enabler
from tools.launcher import processes


@dataclasses.dataclass(frozen=True)
class Server:
  """The server's name and a lambda to launch it."""

  name: str
  start: Callable[[], subprocess.Popen[str]]


class Launcher:
  """The launcher class."""

  url: str
  servers: list[Server]

  def __init__(self, url: str, servers: list[Server]) -> None:
    """Initialize the launcher."""
    self.url = url
    self.servers = servers

  def start_servers_and_launch_browser(self) -> int:
    """Launch the servers and browser."""
    # Configure logging
    logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")
    logger = logging.getLogger(__name__)

    ansi_enabler.enable_on_win32()

    # Begin
    server_processes: list[subprocess.Popen[str]] = []
    try:
      for server in self.servers:
        logger.info("Starting servers [%s]...", server.name)
        server_process = server.start()
        server_processes.append(server_process)
        threading.Thread(target=processes.stream_output, args=(server.name, server_process), daemon=True).start()

      # Allow the servers some time to bind the port
      time.sleep(2)

      logger.info("Opening browser at %s", self.url)
      if not webbrowser.open(self.url, new=2):
        logger.warning("Failed to open browser.")

      return_code = 0
      for server_process in server_processes:
        return_code |= server_process.wait()

      sys.exit(return_code)

    except KeyboardInterrupt:
      logger.info("Stopping servers...")
      for server_process in server_processes:
        processes.stop_process(server_process)
      sys.exit(0)
