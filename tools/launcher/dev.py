"""Run supervised local backend and Vite HMR dev servers, then launch the browser."""

import logging
import secrets
import sys
from collections.abc import Sequence

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


DEV_TOKEN_BYTES = 32
USAGE = "Usage: python -m tools.launcher.dev"


def main() -> None:
  """CLI entrypoint to launch supervised backend and Vite dev servers."""
  sys.exit(run_cli())


def run_cli(argv: Sequence[str] | None = None) -> int:
  """Launch supervised dev servers; return 0 on clean exit, 1 on server failure, or 2 on usage."""
  raw_args = sys.argv[1:] if argv is None else argv
  if raw_args:
    sys.stderr.write(f"{USAGE}\n")
    return 2
  logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")
  cfg = processes.load_launcher_config()
  backend_url = f"http://127.0.0.1:{cfg.backend_port}"
  ready_marker = f"{cfg.ready_marker_prefix} {backend_url}/"
  vite_url = f"http://127.0.0.1:{cfg.frontend_port}/"
  dev_token = secrets.token_hex(DEV_TOKEN_BYTES)
  servers = [
    Server(
      cfg.backend_bin,
      backend_url,
      lambda: processes.start_backend_dev(dev_token, cfg),
      ready_marker=ready_marker,
    ),
    Server(
      "vite_server",
      vite_url,
      lambda: processes.start_vite_server(dev_token, cfg),
      ready_marker=vite_url,
    ),
  ]
  launcher = Launcher(vite_url, servers)
  return launcher.start_servers_and_launch_browser()


if __name__ == "__main__":
  main()
