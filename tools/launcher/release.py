"""Run release/fractal_explorer and then launch the browser."""

import logging
import sys

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


FRACTAL_EXPLORER_URL = "http://127.0.0.1:3000"


def main() -> None:
  """Run fractal_explorer and then launch the browser."""
  logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")
  servers = [Server("fractal_explorer", FRACTAL_EXPLORER_URL, processes.start_fractal_explorer_release)]
  launcher = Launcher(FRACTAL_EXPLORER_URL, servers)
  sys.exit(launcher.start_servers_and_launch_browser())


if __name__ == "__main__":
  main()
