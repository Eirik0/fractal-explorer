"""Tests for dynamic path-routed lens selection, scoped neighborhoods, and prompt construction."""

import tempfile
import unittest
from pathlib import Path

from review_loop.git_diff import DiffBundle
from review_loop.rubric import (
  ALL_LENS_IDS,
  CHECKLIST_REL_PATH,
  ReviewContext,
  build_prompt,
  load_lens_specs,
  select_active_lens_ids,
  wrap_code_fence,
)


TRACKED_SAMPLE = [
  "AGENTS.md",
  "justfile",
  "README.md",
  ".cspell.json",
  ".github/ci.toml",
  ".github/workflows/ci.yaml",
  ".agents/skills/review-loop/SKILL.md",
  CHECKLIST_REL_PATH,
  "crates/fractal_core/src/cartesian_space.rs",
  "crates/fractal_engine/src/render.rs",
  "crates/fractal_engine/src/render/frame.rs",
  "crates/fractal_server/src/render.rs",
  "crates/fractal_server/src/render/renderer.rs",
  "fractal-explorer-ui/index.html",
  "fractal-explorer-ui/package.json",
  "fractal-explorer-ui/tsconfig.json",
  "fractal-explorer-ui/src/api.ts",
  "fractal-explorer-ui/src/main.ts",
  "fractal-explorer-ui/src/viewport.ts",
  "fractal-explorer-ui/src/settings/controller.ts",
  "fractal-explorer-ui/src/settings/render.settings.ts",
  "fractal-explorer-ui/src/worker/client.worker.ts",
  "tools/ci/generator.py",
  "tools/launcher/dev.py",
  "tools/linters/oxlint/index.ts",
]


class TestRubric(unittest.TestCase):
  def test_dynamic_routing_activates_only_matching_domain_specialists(self) -> None:
    self.assertEqual(
      select_active_lens_ids(["fractal-explorer-ui/src/style.css", ".cspell.json", "README.md"]),
      ["simplification-architecture", "idioms-tests-docs", "ui-layout-css-a11y"],
    )
    self.assertEqual(
      select_active_lens_ids(
        [
          ".github/ci.toml",
          "tools/ci/generator.py",
          "justfile",
          "fractal-explorer-ui/package.json",
          "fractal-explorer-ui/tsconfig.json",
        ]
      ),
      ["simplification-architecture", "idioms-tests-docs", "ci-build-tooling"],
    )
    self.assertEqual(
      select_active_lens_ids(["crates\\fractal_core\\src\\cartesian_space.rs"]),
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math"],
    )
    self.assertEqual(
      select_active_lens_ids(["fractal-explorer-ui/src/worker/client.worker.ts"]),
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math"],
    )
    self.assertEqual(
      select_active_lens_ids(["tools/launcher/dev.py"]),
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math"],
    )
    self.assertEqual(
      select_active_lens_ids(["tools/linters/oxlint/index.ts", ".agents/skills/review-loop/SKILL.md"]),
      ["simplification-architecture", "idioms-tests-docs", "linters-agentic-meta"],
    )
    self.assertEqual(
      select_active_lens_ids(
        ["crates/fractal_engine/src/render/frame.rs", "fractal-explorer-ui/src/settings/overlay.settings.ts"]
      ),
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math", "ui-layout-css-a11y"],
    )
    self.assertEqual(
      select_active_lens_ids(["fractal-explorer-ui/src/viewport.ts"]),
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math", "ui-layout-css-a11y"],
    )
    self.assertEqual(
      select_active_lens_ids(["fractal-explorer-ui/src/api.ts"]),
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math", "ui-layout-css-a11y"],
    )
    self.assertEqual(
      select_active_lens_ids(["README.md", ".cspell.json"]),
      ["simplification-architecture", "idioms-tests-docs"],
    )
    self.assertEqual(
      select_active_lens_ids(["crates/fractal_server/Cargo.toml", "deny.toml", ".gitignore", ".vscode/extensions.json"]),
      ["simplification-architecture", "idioms-tests-docs", "ci-build-tooling"],
    )
    self.assertEqual(
      select_active_lens_ids(["fractal-explorer-ui/src/wire.api.ts"]),
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math", "ui-layout-css-a11y"],
    )
    self.assertEqual(
      select_active_lens_ids(["fractal-explorer-ui/src/settings/panel.dom.ts"]),
      ["simplification-architecture", "idioms-tests-docs", "ui-layout-css-a11y"],
    )

  def test_live_checklist_slicing_preserves_lens_isolation(self) -> None:
    full_stack = ["crates/fractal_engine/src/render/frame.rs", "fractal-explorer-ui/src/style.css"]
    specs = load_lens_specs(full_stack)
    self.assertEqual(
      [spec.lens_id for spec in specs],
      ["simplification-architecture", "idioms-tests-docs", "systems-concurrency-math", "ui-layout-css-a11y"],
    )
    for spec in specs:
      self.assertIn("## Classification Contract", spec.rubric_markdown)
      self.assertIn(f"## Lens [{spec.lens_id}]", spec.rubric_markdown)
      for other_id in ALL_LENS_IDS:
        if other_id != spec.lens_id:
          self.assertNotIn(f"## Lens [{other_id}]", spec.rubric_markdown)

  def test_scoped_neighborhood_includes_child_modules_and_excludes_touched_and_unrelated(self) -> None:
    bundle = DiffBundle(
      changed_files=["fractal-explorer-ui/src/api.ts", "crates/fractal_server/src/render.rs"],
      file_labels=["fractal-explorer-ui/src/api.ts", "crates/fractal_server/src/render.rs"],
      inline_diff="diff --git a/fractal-explorer-ui/src/api.ts b/fractal-explorer-ui/src/api.ts\n+export type X = 1;",
      omitted_files=[],
    )
    context = ReviewContext(
      diff_bundle=bundle,
      tracked_files=TRACKED_SAMPLE,
      user_goal="Keep wire contracts minimal.",
      prior_fixes="",
      approved_decisions="- Keep explicit api.ts boundary types.",
    )
    specs = {spec.lens_id: spec for spec in load_lens_specs(bundle.changed_files)}

    ui_prompt = build_prompt(specs["ui-layout-css-a11y"], context)
    self.assertIn("## User Goal (Product / UX Intent Only)", ui_prompt)
    self.assertIn("## User-Approved Architectural Decisions (Do Not Revisit)", ui_prompt)
    self.assertIn("- Keep explicit api.ts boundary types.", ui_prompt)
    self.assertIn(f"NEVER call `read_file` on `{CHECKLIST_REL_PATH}`", ui_prompt)
    self.assertIn("- fractal-explorer-ui/src/settings/controller.ts", ui_prompt)
    self.assertIn("- fractal-explorer-ui/src/main.ts", ui_prompt)
    self.assertNotIn("- fractal-explorer-ui/src/api.ts\n", ui_prompt.split("## Scoped Neighborhood Files")[1])
    self.assertNotIn("render.rs", ui_prompt.split("## Scoped Neighborhood Files")[1])
    self.assertNotIn("generator.py", ui_prompt)
    self.assertNotIn("client.worker.ts", ui_prompt)
    self.assertNotIn(f"- {CHECKLIST_REL_PATH}", ui_prompt)

    sys_prompt = build_prompt(specs["systems-concurrency-math"], context)
    self.assertIn("- crates/fractal_server/src/render/renderer.rs", sys_prompt)
    self.assertIn("- fractal-explorer-ui/src/viewport.ts", sys_prompt)
    self.assertIn("- fractal-explorer-ui/src/worker/client.worker.ts", sys_prompt)
    self.assertNotIn("controller.ts", sys_prompt)

    worker_bundle = DiffBundle(
      changed_files=["fractal-explorer-ui/src/worker/client.worker.ts"],
      file_labels=["fractal-explorer-ui/src/worker/client.worker.ts"],
      inline_diff="diff --git a/fractal-explorer-ui/src/worker/client.worker.ts b/x\n+// ok",
      omitted_files=[],
    )
    worker_ctx = ReviewContext(diff_bundle=worker_bundle, tracked_files=TRACKED_SAMPLE, user_goal="", prior_fixes="")
    worker_specs = {spec.lens_id: spec for spec in load_lens_specs(worker_bundle.changed_files)}
    worker_sys_prompt = build_prompt(worker_specs["systems-concurrency-math"], worker_ctx)
    self.assertIn("- fractal-explorer-ui/src/api.ts", worker_sys_prompt)
    self.assertIn("- fractal-explorer-ui/src/viewport.ts", worker_sys_prompt)

    docs_prompt = build_prompt(specs["idioms-tests-docs"], context)
    self.assertIn("- README.md", docs_prompt)

  def test_malformed_checklist_raises_value_error(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      bad = Path(tmp) / "checklist.md"
      bad.write_text("# Rubric\n\n## Lens [unknown-lens] — Bad\n1. Nope\n", encoding="utf-8")
      with self.assertRaises(ValueError):
        load_lens_specs(["justfile"], checklist_path=bad)

  def test_wrap_code_fence_expands_past_embedded_backticks(self) -> None:
    fenced = wrap_code_fence("code with ```` four backticks", "markdown")
    self.assertTrue(fenced.startswith("`````markdown\n"))
    self.assertTrue(fenced.endswith("\n`````"))
