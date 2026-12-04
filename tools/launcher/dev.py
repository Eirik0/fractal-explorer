"""Run debug/fractal_explorer and vite, and then launch the browser."""

import logging
import secrets
import sys

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


FRACTAL_EXPLORER_URL = "http://127.0.0.1:3000"
FRACTAL_EXPLORER_READY_MARKER = f"Listening on {FRACTAL_EXPLORER_URL}/"
VITE_SERVER_URL = "http://127.0.0.1:5173/"
DEV_TOKEN_BYTES = 32


def main() -> None:
  """Run fractal_explorer and vite, then launch the browser."""
  logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")
  dev_token = secrets.token_hex(DEV_TOKEN_BYTES)
  servers = [
    Server(
      "fractal_explorer",
      FRACTAL_EXPLORER_URL,
      lambda: processes.start_fractal_explorer_dev(dev_token),
      ready_marker=FRACTAL_EXPLORER_READY_MARKER,
    ),
    Server(
      "vite_server",
      VITE_SERVER_URL,
      lambda: processes.start_vite_server(dev_token),
      ready_marker=VITE_SERVER_URL,
    ),
  ]
  launcher = Launcher(VITE_SERVER_URL, servers)
  sys.exit(launcher.start_servers_and_launch_browser())


if __name__ == "__main__":
  main()
