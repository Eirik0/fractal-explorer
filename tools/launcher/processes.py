"""Shared logic for the fractal_explorer and vite processes."""

import os
import subprocess
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Literal, TypedDict


STOP_TIMEOUT_SECONDS = 5
DEV_AUTH_ENV_VAR = "FRACTAL_EXPLORER_DEV_TOKEN"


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


def _env_with_dev_token(dev_token: str | None) -> dict[str, str] | None:
  if dev_token is None:
    return None
  return {**os.environ, DEV_AUTH_ENV_VAR: dev_token}


def _start_fractal_explorer(profile: Literal["debug", "release"], dev_token: str | None = None) -> subprocess.Popen[str]:
  """Start the compiled fractal_explorer binary for the given Cargo profile."""
  binary_name = "fractal_explorer.exe" if sys.platform == "win32" else "fractal_explorer"
  binary_path = Path("target") / profile / binary_name
  return subprocess.Popen([str(binary_path)], env=_env_with_dev_token(dev_token), **PROCESS_CONFIG)  # noqa: S603


def start_fractal_explorer_release() -> subprocess.Popen[str]:
  """Start release/fractal_explorer."""
  return _start_fractal_explorer("release")


def start_fractal_explorer_dev(dev_token: str) -> subprocess.Popen[str]:
  """Start debug/fractal_explorer with the shared dev proxy token."""
  return _start_fractal_explorer("debug", dev_token=dev_token)


def start_vite_server(dev_token: str) -> subprocess.Popen[str]:
  """Start vite directly via node on 127.0.0.1:5173 without port fallback."""
  return subprocess.Popen(
    [  # noqa: S607
      "node",
      "./node_modules/vite/bin/vite.js",
      "./fractal-explorer-ui",
      "--host",
      "127.0.0.1",
      "--port",
      "5173",
      "--strictPort",
    ],
    env=_env_with_dev_token(dev_token),
    **PROCESS_CONFIG,
  )


def stream_output(name: str, process: subprocess.Popen[str], on_line: Callable[[str], None] | None = None) -> None:
  """Stream output from the process to stdout with the process name as a prefix."""
  stdout = process.stdout
  if stdout is None:
    return
  try:
    for line in stdout:
      if on_line is not None:
        on_line(line)
      sys.stdout.write(f"{name}: {line}")
      sys.stdout.flush()
  finally:
    stdout.close()


def stop_process(process: subprocess.Popen[str]) -> None:
  """Terminate the process and wait for it to stop, killing it on timeout."""
  if process.poll() is not None:
    return
  process.terminate()
  try:
    process.wait(timeout=STOP_TIMEOUT_SECONDS)
  except subprocess.TimeoutExpired:
    process.kill()
    process.wait()
