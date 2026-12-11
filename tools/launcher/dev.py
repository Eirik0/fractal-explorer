"""Run debug/fractal_explorer and vite, and then launch the browser."""

import logging
import secrets
import sys
from collections.abc import Sequence

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


FRACTAL_EXPLORER_URL = "http://127.0.0.1:3000"
FRACTAL_EXPLORER_READY_MARKER = f"Listening on {FRACTAL_EXPLORER_URL}/"
VITE_SERVER_URL = "http://127.0.0.1:5173/"
DEV_TOKEN_BYTES = 32
USAGE = "Usage: python -m tools.launcher.dev"


def run_cli(argv: Sequence[str] | None = None) -> int:
  """Launch supervised dev servers and return 0 on clean exit, 1 on server failure, or 2 on usage error."""
  raw_args = sys.argv[1:] if argv is None else argv
  if raw_args:
    sys.stderr.write(f"{USAGE}\n")
    return 2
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
  return launcher.start_servers_and_launch_browser()


def main() -> None:
  """CLI entrypoint to run fractal_explorer and vite, then launch the browser."""
  sys.exit(run_cli())


if __name__ == "__main__":
  main()
