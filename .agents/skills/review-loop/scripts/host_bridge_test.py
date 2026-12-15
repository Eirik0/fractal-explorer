"""Unit and end-to-end tests for host_bridge delegating review_loop to uv Python 3.15+."""

import asyncio
import io
import os
import subprocess
import sys
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import cast

import pytest

import host_bridge
from review_loop.arbiter.arbitrate import ARBITER_ROLE_TITLE
from review_loop.arbiter.macro import MACRO_ROLE_TITLE
from review_loop.decoders import load_json_value
from review_loop.git_test_support import git_commit_all, init_git_repo, run_git_cmd


def test_host_bridge_gating_short_circuits_empty_diff_and_handles_trajectory_edge_cases(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  trajectory_calls = 0
  captured_payloads: list[Mapping[str, object]] = []

  async def fake_trajectory(**kwargs: object) -> Sequence[Mapping[str, object]]:
    nonlocal trajectory_calls
    if kwargs.get("tools") == ["ask_question"]:
      return ()
    trajectory_calls += 1
    return ({"output": '{"digest_snapshot": {}}'}, {"output": 123})

  def fake_invoke(_cmd: str, payload: Mapping[str, object], _root: Path) -> dict[str, object]:
    captured_payloads.append(payload)
    return {"done": True, "report": {"status": "clean", "auto_fix": []}}

  async def fail_agent(_prompt: str, **_kwargs: object) -> Mapping[str, object]:
    pytest.fail("agent must not run when prepare returns done=True")

  async def fail_parallel(
    _items: Sequence[Mapping[str, object]],
    _fn: Callable[[Mapping[str, object]], Awaitable[Mapping[str, object]]],
  ) -> list[Mapping[str, object]]:
    pytest.fail("parallel must not run when prepare returns done=True")

  monkeypatch.setattr(host_bridge, "_invoke_workflow_cli", fake_invoke)

  for args in (
    {"prior_fixes": None},
    {"prior_fixes": "Fixed step.", "prior_digest": {"base_rev": "abc"}},
    {"prior_fixes": "Fixed step.", "prior_digest": ""},
  ):
    stdout = io.StringIO()
    monkeypatch.setattr(sys, "stdout", stdout)
    asyncio.run(
      host_bridge.run_review_via_uv(
        {
          "args": args,
          "log": lambda *_parts: None,
          "phase": lambda _name: None,
          "agent": fail_agent,
          "parallel": fail_parallel,
          "trajectory": fake_trajectory,
        },
        repo_root=tmp_path,
      )
    )
    short_report = cast("dict[str, object]", load_json_value(stdout.getvalue()))
    assert short_report["status"] == "clean"

  assert trajectory_calls == 1
  assert captured_payloads[0]["trajectory_steps"] == []
  assert captured_payloads[1]["trajectory_steps"] == []
  assert captured_payloads[2]["trajectory_steps"] == [{"output": '{"digest_snapshot": {}}'}]

  async def fake_ask_trajectory(**kwargs: object) -> Sequence[Mapping[str, object]]:
    assert kwargs.get("tools") == ["ask_question"]
    return (
      {
        "args": {"questions": [{"question": "Enable allow-unwrap-in-tests?"}]},
        "output": "Duration: 5s\nA1: (Recommended) Enable in .clippy.toml",
      },
      {"args": "malformed", "output": None},
    )

  stdout_ask = io.StringIO()
  monkeypatch.setattr(sys, "stdout", stdout_ask)
  asyncio.run(
    host_bridge.run_review_via_uv(
      {
        "args": {},
        "log": lambda *_parts: None,
        "phase": lambda _name: None,
        "agent": fail_agent,
        "parallel": fail_parallel,
        "trajectory": fake_ask_trajectory,
      },
      repo_root=tmp_path,
    )
  )
  assert captured_payloads[-1]["ask_steps"] == [
    {
      "question": "Enable allow-unwrap-in-tests?",
      "output": "Duration: 5s\nA1: (Recommended) Enable in .clippy.toml",
    }
  ]

  monkeypatch.undo()
  monkeypatch.setattr(host_bridge, "resolve_uv_executable", lambda: "/usr/bin/uv")
  monkeypatch.setattr(
    host_bridge.subprocess,
    "run",
    lambda cmd, **_kw: subprocess.CompletedProcess(cmd, 1, "", "ValueError: Unknown git base"),
  )
  with pytest.raises(RuntimeError, match="Unknown git base"):
    host_bridge._invoke_workflow_cli("prepare", {}, tmp_path)


def test_resolve_uv_executable_skips_cwd_handles_oserror_and_quoted_windows_path(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  cwd_dir = tmp_path / "cwd_dir"
  cwd_dir.mkdir()
  bin_dir = tmp_path / "bin_dir"
  bin_dir.mkdir()
  bad_dir = tmp_path / "bad_dir"

  exe_name = "uv.exe" if os.name == "nt" else "uv"
  for folder in (cwd_dir, bin_dir):
    candidate = folder / exe_name
    candidate.write_bytes(b"#!/bin/sh\n")
    candidate.chmod(0o755)

  monkeypatch.chdir(cwd_dir)
  orig_resolve = Path.resolve

  def guarded_resolve(self: Path, strict: bool = False) -> Path:
    if self == bad_dir:
      raise OSError
    return orig_resolve(self, strict=strict)

  monkeypatch.setattr(Path, "resolve", guarded_resolve)
  bin_entry = f'"{bin_dir}"' if os.name == "nt" else str(bin_dir)
  raw_path = os.pathsep.join([str(cwd_dir), str(bad_dir), bin_entry])
  resolved = host_bridge.resolve_uv_executable(env={"PATH": raw_path, "LOCALAPPDATA": ""})
  assert Path(resolved).parent == bin_dir


def test_host_bridge_executes_prepare_aggregate_and_arbitrate_via_uv_python315(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
  src_dir = repo / "crates" / "app_core" / "src"
  src_dir.mkdir(parents=True)
  (src_dir / "space.rs").write_text("pub struct Space;\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "bridge-check")
  (src_dir / "space.rs").write_text("pub struct Space;\npub fn step() {}\n", encoding="utf-8")

  spawned_roles: list[str] = []

  async def fake_agent(_prompt: str, **kwargs: object) -> Mapping[str, object]:
    role = str(kwargs.get("role", ""))
    spawned_roles.append(role)
    if MACRO_ROLE_TITLE in role:
      return {"challenges": []}
    if "simplification-architecture" in role:
      return {
        "findings": [
          {
            "disposition": "needs_decision",
            "severity": "medium",
            "file": "crates/app_core/src/space.rs",
            "line_start": 1,
            "line_end": 2,
            "symbol": "step",
            "title": "Step signature choice",
            "reachability": "step()",
            "why": "Trade-off",
            "recommendation": "Keep step method pure.",
          }
        ]
      }
    if role == ARBITER_ROLE_TITLE:
      return {
        "vetoed_ids": [],
        "promoted_auto_fixes": [
          {
            "source_id": "D1",
            "why": "Dominated by Law 1 pure functional core.",
            "fix": "Keep step() pure without I/O.",
          }
        ],
        "decisions": [],
        "architectural_notes": ["Executed via uv Python 3.15 subprocess bridge."],
      }
    return {"findings": []}

  async def fake_parallel(
    items: Sequence[Mapping[str, object]],
    fn: Callable[[Mapping[str, object]], Awaitable[Mapping[str, object]]],
  ) -> list[Mapping[str, object]]:
    return [await fn(item) for item in items]

  async def fake_trajectory(**_kwargs: object) -> Sequence[Mapping[str, object]]:
    return ()

  runtime: dict[str, object] = {
    "args": {"base": "HEAD", "model": "flash", "user_goal": "Verify uv Python 3.15 bridge"},
    "log": lambda *_parts: None,
    "phase": lambda _name: None,
    "agent": fake_agent,
    "parallel": fake_parallel,
    "trajectory": fake_trajectory,
  }
  stdout = io.StringIO()
  monkeypatch.setattr(sys, "stdout", stdout)
  asyncio.run(host_bridge.run_review_via_uv(runtime, repo_root=repo))

  report = cast("dict[str, object]", load_json_value(stdout.getvalue()))
  assert report["status"] == "action_required"
  assert report["arbiter_ran"] is True
  assert ARBITER_ROLE_TITLE in spawned_roles
  review_map = cast("dict[str, object]", report["review_map"])
  assert review_map["architectural_notes"] == ["Executed via uv Python 3.15 subprocess bridge."]
