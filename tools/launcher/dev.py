"""Run supervised local backend and Vite HMR dev servers, then optionally launch the browser."""

import argparse
import logging
import secrets
import sys
from collections.abc import Sequence
from typing import TextIO

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


DEV_TOKEN_BYTES = 32


class _DevArgs(argparse.Namespace):
  help: bool = False
  no_open: bool = False


def main() -> None:
  """CLI entrypoint to launch supervised backend and Vite dev servers."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Launch supervised dev servers; return 0 on clean exit, 1 on server failure, or 2 on usage."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  raw_args = list(sys.argv[1:] if argv is None else argv)
  parser = _build_parser()
  try:
    args, unknown = parser.parse_known_args(raw_args, namespace=_DevArgs())
  except argparse.ArgumentError as error:
    stderr.write(f"{parser.format_usage()}{parser.prog}: error: {error}\n")
    return 2
  if unknown:
    joined = " ".join(unknown)
    stderr.write(f"{parser.format_usage()}{parser.prog}: error: unrecognized arguments: {joined}\n")
    return 2
  if args.help:
    stdout.write(parser.format_help())
    return 0

  logging.basicConfig(level=logging.INFO, format="%(levelname)s: %(message)s")
  config = processes.load_launcher_config()
  backend_url = f"http://127.0.0.1:{config.backend_port}"
  ready_marker = f"{config.ready_marker_prefix} {backend_url}/"
  vite_url = f"http://127.0.0.1:{config.frontend_port}/"
  dev_token = secrets.token_hex(DEV_TOKEN_BYTES)
  servers = [
    Server(
      config.backend_bin,
      backend_url,
      lambda: processes.start_backend_dev(dev_token, config),
      ready_marker=ready_marker,
    ),
    Server(
      "vite_server",
      vite_url,
      lambda: processes.start_vite_server(dev_token, config),
      ready_marker=vite_url,
    ),
  ]
  launcher = Launcher(vite_url, servers, open_browser=not args.no_open)
  return launcher.start_servers_and_launch_browser()


def _build_parser() -> argparse.ArgumentParser:
  parser = argparse.ArgumentParser(
    prog="python -m tools.launcher.dev",
    description="Launch supervised local backend and Vite HMR dev servers.",
    add_help=False,
    exit_on_error=False,
  )
  parser.add_argument(
    "-h",
    "--help",
    action="store_true",
    help="Show this help message and exit.",
  )
  parser.add_argument(
    "--no-open",
    action="store_true",
    help="Do not automatically open the browser once ready.",
  )
  return parser


if __name__ == "__main__":
  main()
