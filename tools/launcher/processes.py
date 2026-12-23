"""Shared process lifecycle helpers for supervised backend and Vite HMR dev servers."""

import dataclasses
import os
import subprocess
import sys
from collections.abc import Callable, Mapping
from pathlib import Path
from typing import IO, Literal, TypedDict, cast

from tools.ci.decoders import load_toml_object
from tools.ci.git_cli import resolve_executable


REPO_ROOT = Path(__file__).resolve().parents[2]
STOP_TIMEOUT_SECONDS = 5


@dataclasses.dataclass(frozen=True)
class LauncherConfig:
  """Declarative local development server settings loaded from project.toml [launcher]."""

  backend_bin: str
  backend_port: int
  dev_auth_env: str
  frontend_dir: str
  frontend_port: int
  ready_marker_prefix: str
  page_dir: str = ""
  page_dev_port: int = 5174
  page_preview_port: int = 4173


class _ProcessConfig(TypedDict):
  stdout: int
  stderr: int
  text: Literal[True]
  encoding: str
  errors: str
  bufsize: int


PROCESS_CONFIG: _ProcessConfig = {
  "stdout": subprocess.PIPE,
  "stderr": subprocess.STDOUT,
  "text": True,
  "encoding": "utf-8",
  "errors": "replace",
  "bufsize": 1,
}


def start_backend_dev(
  dev_token: str,
  config: LauncherConfig | None = None,
) -> subprocess.Popen[str]:
  """Start the debug backend binary on 127.0.0.1:<backend_port> with --no-open and dev token."""
  resolved_config = load_launcher_config() if config is None else config
  binary_name = (
    f"{resolved_config.backend_bin}.exe" if sys.platform == "win32" else resolved_config.backend_bin
  )
  binary_path = str(REPO_ROOT / "target" / "debug" / binary_name)
  return subprocess.Popen(
    [binary_path, "--port", str(resolved_config.backend_port), "--no-open"],
    cwd=REPO_ROOT,
    env=_env_with_dev_token(resolved_config.dev_auth_env, dev_token),
    **PROCESS_CONFIG,
  )


def start_vite_server(
  dev_token: str,
  config: LauncherConfig | None = None,
) -> subprocess.Popen[str]:
  """Start Vite directly via node on 127.0.0.1:<frontend_port> without port fallback."""
  resolved_config = load_launcher_config() if config is None else config
  return subprocess.Popen(
    [
      resolve_executable("node"),
      "./node_modules/vite/bin/vite.js",
      "--config",
      f"./{resolved_config.frontend_dir}/vite.config.ts",
      "--host",
      "127.0.0.1",
      "--port",
      str(resolved_config.frontend_port),
      "--strictPort",
    ],
    cwd=REPO_ROOT,
    env=_env_with_dev_token(resolved_config.dev_auth_env, dev_token),
    **PROCESS_CONFIG,
  )


def start_vite_page_server(
  *,
  preview: bool,
  no_coi: bool = False,
  config: LauncherConfig | None = None,
) -> subprocess.Popen[str]:
  """Start Vite dev or static preview server for the browser page target without port fallback."""
  resolved_config = load_launcher_config() if config is None else config
  port = resolved_config.page_preview_port if preview else resolved_config.page_dev_port
  subcommand = ["preview"] if preview else []
  env = dict(os.environ)
  if no_coi:
    env["PAGE_NO_COI"] = "1"
  else:
    env.pop("PAGE_NO_COI", None)
  return subprocess.Popen(
    [
      resolve_executable("node"),
      "./node_modules/vite/bin/vite.js",
      *subcommand,
      "--config",
      f"./{resolved_config.page_dir}/vite.config.ts",
      "--host",
      "127.0.0.1",
      "--port",
      str(port),
      "--strictPort",
    ],
    cwd=REPO_ROOT,
    env=env,
    **PROCESS_CONFIG,
  )


def load_launcher_config(repo_root: Path | None = None) -> LauncherConfig:
  """Read and validate [launcher] settings from project.toml."""
  resolved_root = REPO_ROOT if repo_root is None else repo_root
  manifest_path = resolved_root / "project.toml"
  document = load_toml_object(manifest_path.read_text(encoding="utf-8"))
  raw_launcher = document.get("launcher")
  if not isinstance(raw_launcher, Mapping):
    message = f"Missing [launcher] table in {manifest_path}"
    raise TypeError(message)
  table = cast("Mapping[str, object]", raw_launcher)
  return LauncherConfig(
    backend_bin=str(table["backend_bin"]),
    backend_port=int(cast("int", table["backend_port"])),
    dev_auth_env=str(table["dev_auth_env"]),
    frontend_dir=str(table["frontend_dir"]).strip("/"),
    frontend_port=int(cast("int", table["frontend_port"])),
    ready_marker_prefix=str(table.get("ready_marker_prefix", "Listening on")),
    page_dir=str(table.get("page_dir", "")).strip("/"),
    page_dev_port=int(cast("int", table.get("page_dev_port", 5174))),
    page_preview_port=int(cast("int", table.get("page_preview_port", 4173))),
  )


def stream_output(
  name: str,
  process: subprocess.Popen[str],
  on_line: Callable[[str], None] | None = None,
) -> None:
  """Stream output from the process to stdout with the process name as a prefix."""
  raw_stdout: object = process.stdout
  if raw_stdout is None:
    return
  stdout = cast("IO[str]", raw_stdout)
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


def _env_with_dev_token(env_var: str, dev_token: str) -> dict[str, str]:
  return {**os.environ, env_var: dev_token}
