"""Tests for live checklist.md addendum slicing and end-to-end async run_review."""

import asyncio
import io
import json
import subprocess
import tempfile
import unittest
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from unittest.mock import patch

from review_loop import run_review
from review_loop.rubric import LensSpec, load_lens_specs, wrap_code_fence


class TestWorkflow(unittest.TestCase):
  def test_live_checklist_slicing_and_path_triggered_addenda(self) -> None:
    ui_only = load_lens_specs(["fractal-explorer-ui/src/style.css"])
    self.assertEqual(len(ui_only), 3)
    for spec in ui_only:
      self.assertNotIn("## Addendum [", spec.rubric_markdown)

    perturbation_specs = load_lens_specs(["fractal_explorer/src/cartesian_space.rs"])
    self.assertIn("## Addendum [numerical-perturbation]", perturbation_specs[0].rubric_markdown)
    self.assertNotIn("## Addendum [numerical-perturbation]", perturbation_specs[1].rubric_markdown)

    vm_specs = load_lens_specs(["fractal_explorer/src/formula/vm.rs"])
    self.assertIn("## Addendum [formula-compiler-vm]", vm_specs[0].rubric_markdown)
    self.assertIn("## Addendum [formula-compiler-vm]", vm_specs[1].rubric_markdown)
    self.assertNotIn("## Addendum [formula-compiler-vm]", vm_specs[2].rubric_markdown)

  def test_wrap_code_fence_expands_past_embedded_backticks(self) -> None:
    fenced = wrap_code_fence("code with ```` four backticks", "markdown")
    self.assertTrue(fenced.startswith("`````markdown\n"))
    self.assertTrue(fenced.endswith("\n`````"))

  def test_run_review_executes_mock_runtime_and_reports_json(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      subprocess.run(["git", "init", str(repo)], check=True, capture_output=True)  # noqa: S603, S607
      subprocess.run(["git", "-C", str(repo), "config", "user.email", "t@e.com"], check=True, capture_output=True)  # noqa: S603, S607
      subprocess.run(["git", "-C", str(repo), "config", "user.name", "T"], check=True, capture_output=True)  # noqa: S603, S607
      (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
      subprocess.run(["git", "-C", str(repo), "add", "-A"], check=True, capture_output=True)  # noqa: S603, S607
      subprocess.run(["git", "-C", str(repo), "commit", "-m", "init"], check=True, capture_output=True)  # noqa: S603, S607

      (repo / "README.md").write_text("# Updated\n", encoding="utf-8")

      logs: list[str] = []
      phases: list[str] = []

      async def fake_agent(prompt: str, **_kwargs: object) -> Mapping[str, object]:
        self.assertIn("README.md", prompt)
        return {"findings": []}

      async def fake_parallel(
        items: Sequence[LensSpec],
        fn: Callable[[LensSpec], Awaitable[Mapping[str, object]]],
      ) -> list[Mapping[str, object]]:
        return [await fn(item) for item in items]

      def fake_log(*parts: object) -> None:
        logs.append(" ".join(str(p) for p in parts))

      runtime: dict[str, object] = {
        "args": {"base": "HEAD", "scope_note": "Docs update"},
        "log": fake_log,
        "phase": phases.append,
        "agent": fake_agent,
        "parallel": fake_parallel,
      }

      stdout = io.StringIO()
      with patch("sys.stdout", stdout):
        asyncio.run(run_review(runtime, repo_root=repo))

      report = json.loads(stdout.getvalue())
      self.assertEqual(report["status"], "clean")
      self.assertEqual(report["touched_files"], ["README.md"])
      self.assertEqual(len(phases), 3)
      self.assertTrue(logs)
