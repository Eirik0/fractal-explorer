"""Run debug/fractal_explorer, and vite, and then launch the browser."""

import logging
import sys

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


FRACTAL_EXPLORER_URL = "http://127.0.0.1:3000"
VITE_SERVER_URL = "http://127.0.0.1:5173/"


def main() -> None:
  """Run fractal_explorer and vite, then launch the browser."""
  logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")
  servers = [
    Server("fractal_explorer", FRACTAL_EXPLORER_URL, processes.start_fractal_explorer_dev),
    Server("vite_server", VITE_SERVER_URL, processes.start_vite_server),
  ]
  launcher = Launcher(VITE_SERVER_URL, servers)
  sys.exit(launcher.start_servers_and_launch_browser())


if __name__ == "__main__":
  main()
