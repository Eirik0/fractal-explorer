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


def _git(repo: Path, *args: str) -> None:
  subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)  # noqa: S603, S607


def _run_mock_review(repo: Path, base: str, scope_note: str) -> tuple[dict[str, object], list[str]]:
  spawned_prompts: list[str] = []

  async def fake_agent(prompt: str, **_kwargs: object) -> Mapping[str, object]:
    spawned_prompts.append(prompt)
    return {"findings": []}

  async def fake_parallel(
    items: Sequence[LensSpec],
    fn: Callable[[LensSpec], Awaitable[Mapping[str, object]]],
  ) -> list[Mapping[str, object]]:
    return [await fn(item) for item in items]

  def fake_log(*_parts: object) -> None:
    return

  def fake_phase(_name: str) -> None:
    return

  runtime: dict[str, object] = {
    "args": {"base": base, "scope_note": scope_note},
    "log": fake_log,
    "phase": fake_phase,
    "agent": fake_agent,
    "parallel": fake_parallel,
  }
  stdout = io.StringIO()
  with patch("sys.stdout", stdout):
    asyncio.run(run_review(runtime, repo_root=repo))
  return json.loads(stdout.getvalue()), spawned_prompts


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

  def test_run_review_executes_branch_convergence_and_skips_lockfile_only_diffs(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      subprocess.run(["git", "init", "-b", "main", str(repo)], check=True, capture_output=True)  # noqa: S603, S607
      _git(repo, "config", "user.email", "t@e.com")
      _git(repo, "config", "user.name", "T")
      (repo / "AGENTS.md").write_bytes(b"# AGENTS.md\n")
      (repo / "Cargo.lock").write_text("v1\n", encoding="utf-8")
      _git(repo, "add", "-A")
      _git(repo, "commit", "--no-gpg-sign", "-m", "init")

      _git(repo, "switch", "-c", "update-docs")
      (repo / "Cargo.lock").write_text("v2\n", encoding="utf-8")
      lock_report, lock_prompts = _run_mock_review(repo, "HEAD", "Lockfile update")
      self.assertEqual(lock_report["status"], "clean")
      self.assertEqual(lock_report["touched_files"], ["Cargo.lock"])
      self.assertEqual(lock_prompts, [])

      (repo / "README.md").write_text("# Updated\n", encoding="utf-8")
      _git(repo, "add", "-A")
      _git(repo, "commit", "--no-gpg-sign", "-m", "Update README")
      _, single_prompts = _run_mock_review(repo, "main...", "Single commit check")
      self.assertNotIn("## Branch Commit Chain", single_prompts[0])

      (repo / "NOTES.md").write_text("Step 2\n", encoding="utf-8")
      _git(repo, "add", "-A")
      _git(repo, "commit", "--no-gpg-sign", "-m", "Add notes")
      report, branch_prompts = _run_mock_review(repo, "main...", "Docs update")
      self.assertEqual(report["status"], "clean")
      self.assertIn("README.md", str(report["touched_files"]))
      self.assertEqual(len(branch_prompts), 3)
      self.assertIn("## Branch Commit Chain (2)", branch_prompts[0])
      self.assertIn("Update README", branch_prompts[0])
      self.assertIn("Add notes", branch_prompts[0])
