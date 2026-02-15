"""Shared logic for the fractal_explorer and vite processes."""

import dataclasses
import platform
import subprocess
import sys
from typing import Any, Literal, TypedDict


@dataclasses.dataclass(frozen=True)
class _ProcessConfig(TypedDict):
  stdout: int
  stderr: int
  text: Literal[True]
  bufsize: int


PROCESS_CONFIG: _ProcessConfig = {
  "stdout": subprocess.PIPE,
  "stderr": subprocess.STDOUT,
  "text": True,
  "bufsize": 1,
}


def start_fractal_explorer_release() -> subprocess.Popen[str]:
  """Start release/fractal_explorer."""
  match platform.system():
    case "Windows":
      return subprocess.Popen(["./target/release/fractal_explorer.exe"], **PROCESS_CONFIG)
    case _:
      return subprocess.Popen(["./target/release/fractal_explorer"], **PROCESS_CONFIG)


def start_fractal_explorer_dev() -> subprocess.Popen[str]:
  """Start the debug/fractal."""
  match platform.system():
    case "Windows":
      return subprocess.Popen(["./target/debug/fractal_explorer.exe"], **PROCESS_CONFIG)
    case _:
      return subprocess.Popen(["./target/debug/fractal_explorer"], **PROCESS_CONFIG)


def start_vite_server() -> subprocess.Popen[str]:
  """Start vite."""
  match platform.system():
    case "Windows":
      return subprocess.Popen([".\\node_modules\\.bin\\vite.cmd", "./fractal-explorer-ui"], **PROCESS_CONFIG)
    case _:
      return subprocess.Popen(["./node_modules/.bin/vite", "./fractal-explorer-ui"], **PROCESS_CONFIG)


def stream_output(name: str, process: subprocess.Popen[str]) -> None:
  """Stream output from the process to stdout with the process name as a prefix."""
  if process.stdout:
    for line in process.stdout:
      sys.stdout.write(f"{name}: {line}")


def stop_process(process: subprocess.Popen[Any]) -> None:
  """Terminate the process and wait for it to stop."""
  process.terminate()
  process.wait()
