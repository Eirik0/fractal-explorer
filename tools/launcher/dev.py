"""Run debug/fractal_explorer, and vite, and then launch the browser."""

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


VITE_SERVER_URL = "http://localhost:5173/"


def main() -> None:
  """Run fractal_explorer and then launch the browser."""
  servers = [
    Server("fractal_explorer", processes.start_fractal_explorer_dev),
    Server("vite_server", processes.start_vite_server),
  ]
  launcher = Launcher(VITE_SERVER_URL, servers)
  launcher.start_servers_and_launch_browser()


if __name__ == "__main__":
  main()
