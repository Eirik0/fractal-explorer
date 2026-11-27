"""Shared logic for the fractal_explorer and vite processes."""

import platform
import subprocess
import sys
from pathlib import Path
from typing import Any, Literal, TypedDict


STOP_TIMEOUT_SECONDS = 5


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


def _start_fractal_explorer(profile: Literal["debug", "release"]) -> subprocess.Popen[str]:
  """Start the compiled fractal_explorer binary for the given Cargo profile."""
  binary_name = "fractal_explorer.exe" if platform.system() == "Windows" else "fractal_explorer"
  binary_path = Path("target") / profile / binary_name
  return subprocess.Popen([str(binary_path)], **PROCESS_CONFIG)  # noqa: S603


def start_fractal_explorer_release() -> subprocess.Popen[str]:
  """Start release/fractal_explorer."""
  return _start_fractal_explorer("release")


def start_fractal_explorer_dev() -> subprocess.Popen[str]:
  """Start debug/fractal_explorer."""
  return _start_fractal_explorer("debug")


def start_vite_server() -> subprocess.Popen[str]:
  """Start vite directly via node so terminating does not orphan a child process on Windows."""
  return subprocess.Popen(
    ["node", "./node_modules/vite/bin/vite.js", "./fractal-explorer-ui"],  # noqa: S607
    **PROCESS_CONFIG,
  )


def stream_output(name: str, process: subprocess.Popen[str]) -> None:
  """Stream output from the process to stdout with the process name as a prefix."""
  if process.stdout:
    for line in process.stdout:
      sys.stdout.write(f"{name}: {line}")
      sys.stdout.flush()


def stop_process(process: subprocess.Popen[Any]) -> None:
  """Terminate the process and wait for it to stop, killing it on timeout."""
  if process.poll() is not None:
    return
  process.terminate()
  try:
    process.wait(timeout=STOP_TIMEOUT_SECONDS)
  except subprocess.TimeoutExpired:
    process.kill()
    process.wait()
