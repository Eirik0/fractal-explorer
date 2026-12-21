"""Unit tests for tools.launcher.processes."""

import io
import subprocess
from pathlib import Path
from typing import cast

import pytest

from tools.launcher import processes


class _FakePopen:
  stdout: io.StringIO | None
  terminated: int
  killed: int
  waited: list[float | None]
  _poll_values: list[int | None]
  _timeout_once: bool

  def __init__(
    self,
    poll_values: list[int | None],
    output: str = "",
    *,
    timeout_once: bool = False,
  ) -> None:
    self.stdout = io.StringIO(output)
    self.terminated = 0
    self.killed = 0
    self.waited = []
    self._poll_values = list(poll_values)
    self._timeout_once = timeout_once

  def poll(self) -> int | None:
    return self._poll_values.pop(0) if len(self._poll_values) > 1 else self._poll_values[0]

  def terminate(self) -> None:
    self.terminated += 1

  def kill(self) -> None:
    self.killed += 1

  def wait(self, timeout: float | None = None) -> int:
    self.waited.append(timeout)
    if self._timeout_once:
      self._timeout_once = False
      raise subprocess.TimeoutExpired(cmd="srv", timeout=timeout or 5)
    return 0


def _as_popen(fake: _FakePopen) -> subprocess.Popen[str]:
  return cast("subprocess.Popen[str]", cast("object", fake))


def test_stream_output_prefixes_lines_and_closes_pipe(monkeypatch: pytest.MonkeyPatch) -> None:
  fake = _FakePopen([0], "ready\nlistening\n")
  captured = io.StringIO()
  seen: list[str] = []
  monkeypatch.setattr(processes.sys, "stdout", captured)

  processes.stream_output("backend", _as_popen(fake), seen.append)

  assert fake.stdout is not None and fake.stdout.closed
  assert seen == ["ready\n", "listening\n"]
  assert captured.getvalue() == "backend: ready\nbackend: listening\n"


def test_stop_process_graceful_and_timeout_kill() -> None:
  already_done = _FakePopen([0])
  processes.stop_process(_as_popen(already_done))
  assert already_done.terminated == 0

  graceful = _FakePopen([None])
  processes.stop_process(_as_popen(graceful))
  assert graceful.terminated == 1
  assert graceful.killed == 0

  hung = _FakePopen([None], timeout_once=True)
  processes.stop_process(_as_popen(hung))
  assert hung.terminated == 1
  assert hung.killed == 1


@pytest.mark.live_repo
def test_processes_start_dev_with_port_no_open_and_shared_dev_token(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  recorded: list[tuple[list[str], dict[str, str], Path]] = []
  cfg = processes.load_launcher_config()

  def fake_popen(
    cmd: list[str], *, env: dict[str, str], cwd: Path, **_kw: object
  ) -> subprocess.Popen[str]:
    recorded.append((cmd, env, cwd))
    return _as_popen(_FakePopen([0]))

  def fake_resolve(name: str) -> str:
    return str(processes.REPO_ROOT / "bin" / name)

  monkeypatch.setattr(processes.subprocess, "Popen", fake_popen)
  monkeypatch.setattr(processes, "resolve_executable", fake_resolve)

  _ = processes.start_backend_dev("secret-dev-token")
  dev_cmd, dev_env, dev_cwd = recorded[0]
  assert Path(dev_cmd[0]).parent == processes.REPO_ROOT / "target" / "debug"
  assert Path(dev_cmd[0]).stem == cfg.backend_bin
  assert dev_cmd[1:] == ["--port", str(cfg.backend_port), "--no-open"]
  assert dev_env[cfg.dev_auth_env] == "secret-dev-token"
  assert dev_cwd == processes.REPO_ROOT

  _ = processes.start_vite_server("secret-dev-token")
  vite_cmd, vite_env, vite_cwd = recorded[1]
  assert Path(vite_cmd[0]).is_absolute()
  assert "--config" in vite_cmd
  assert f"./{cfg.frontend_dir}/vite.config.ts" in vite_cmd
  assert str(cfg.frontend_port) in vite_cmd
  assert vite_env[cfg.dev_auth_env] == "secret-dev-token"
  assert vite_cwd == processes.REPO_ROOT

  _ = processes.start_vite_page_server(preview=True)
  preview_cmd, preview_env, preview_cwd = recorded[2]
  assert "preview" in preview_cmd
  assert "--config" in preview_cmd
  assert f"./{cfg.page_dir}/vite.config.ts" in preview_cmd
  assert str(cfg.page_preview_port) in preview_cmd
  assert "PAGE_NO_COI" not in preview_env
  assert preview_cwd == processes.REPO_ROOT

  _ = processes.start_vite_page_server(preview=False, no_coi=True)
  page_dev_cmd, page_dev_env, _ = recorded[3]
  assert "preview" not in page_dev_cmd
  assert "--config" in page_dev_cmd
  assert f"./{cfg.page_dir}/vite.config.ts" in page_dev_cmd
  assert str(cfg.page_dev_port) in page_dev_cmd
  assert page_dev_env["PAGE_NO_COI"] == "1"
