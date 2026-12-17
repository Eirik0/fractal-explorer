"""Entrypoint for `python -m tools.tasks.check`."""

import sys

from tools.tasks.check.cli import run_cli


if __name__ == "__main__":
  sys.exit(run_cli())
