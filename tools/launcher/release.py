"""Run release/fractal_explorer and then launch the browser."""

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


FRACTAL_EXPLORER_URL = "http://127.0.0.1:3000"


def main() -> None:
  """Run fractal_explorer and then launch the browser."""
  servers = [Server("fractal_explorer", processes.start_fractal_explorer_release)]
  launcher = Launcher(FRACTAL_EXPLORER_URL, servers)
  launcher.start_servers_and_launch_browser()


if __name__ == "__main__":
  main()
