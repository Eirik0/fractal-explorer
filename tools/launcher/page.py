"""Run supervised local Vite preview or HMR dev server for the static WebAssembly page."""

import argparse
import logging
import sys
from collections.abc import Sequence
from typing import TextIO

from tools.launcher import processes
from tools.launcher.server_launcher import Launcher, Server


class _PageArgs(argparse.Namespace):
  help: bool = False
  dev: bool = False
  no_open: bool = False
  no_coi: bool = False


def main() -> None:
  """CLI entrypoint to launch the supervised static page preview or dev server."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Launch the page server; return 0 on clean exit, 1 on server failure, or 2 on usage error."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  raw_args = list(sys.argv[1:] if argv is None else argv)
  parser = _build_parser()
  try:
    args, unknown = parser.parse_known_args(raw_args, namespace=_PageArgs())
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
  preview = not args.dev
  port = config.page_preview_port if preview else config.page_dev_port
  page_url = f"http://127.0.0.1:{port}/"
  server_name = "vite_preview" if preview else "vite_page_dev"
  servers = [
    Server(
      server_name,
      page_url,
      lambda: processes.start_vite_page_server(
        preview=preview,
        no_coi=args.no_coi,
        config=config,
      ),
      ready_marker=page_url,
    ),
  ]
  launcher = Launcher(page_url, servers, open_browser=not args.no_open)
  return launcher.start_servers_and_launch_browser()


def _build_parser() -> argparse.ArgumentParser:
  parser = argparse.ArgumentParser(
    prog="python -m tools.launcher.page",
    description="Launch supervised local Vite preview or HMR dev server for the static web page.",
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
    "--dev",
    action="store_true",
    help="Run Vite HMR dev server instead of static production preview.",
  )
  parser.add_argument(
    "--no-open",
    action="store_true",
    help="Do not automatically open the browser once ready.",
  )
  parser.add_argument(
    "--no-coi",
    action="store_true",
    help="Omit server COOP/COEP/CORP headers to simulate non-isolated static hosting locally.",
  )
  return parser


if __name__ == "__main__":
  main()
