"""Tests for dynamic path-routed lens selection, scoped neighborhoods, and prompt construction."""

from pathlib import Path

import pytest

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


def test_dynamic_routing_activates_only_matching_domain_specialists() -> None:
  assert select_active_lens_ids(
    ["fractal-explorer-ui/src/style.css", ".cspell.json", "README.md"]
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(
    [
      ".github/ci.toml",
      "tools/ci/generator.py",
      "justfile",
      "pyproject.toml",
      "fractal-explorer-ui/tsconfig.json",
    ]
  ) == ["simplification-architecture", "idioms-tests-docs", "ci-build-tooling"]
  assert select_active_lens_ids(["crates\\fractal_core\\src\\cartesian_space.rs"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(["fractal-explorer-ui/src/worker/client.worker.ts"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(["tools/launcher/dev.py"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    ["tools/linters/oxlint/index.ts", ".agents/skills/review-loop/SKILL.md"]
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(
    [
      "crates/fractal_engine/src/render/frame.rs",
      "fractal-explorer-ui/src/settings/overlay.settings.ts",
    ]
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(["fractal-explorer-ui/src/viewport.ts"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(["fractal-explorer-ui/src/api.ts"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(["docs/proofs/math_01_ieee754_and_kernels.md"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(["docs/style/01_architecture_and_strata.md"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(["docs/style/04_typescript_html_css.md"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ui-layout-css-a11y",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(["tools/repo_lint/src/main.rs", "repo_lint.toml"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ci-build-tooling",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(["README.md", ".cspell.json"]) == [
    "simplification-architecture",
    "idioms-tests-docs",
  ]


def test_live_checklist_slicing_and_scoped_neighborhood() -> None:
  specs_list = load_lens_specs(
    ["crates/fractal_engine/src/render/frame.rs", "fractal-explorer-ui/src/style.css"]
  )
  assert [spec.lens_id for spec in specs_list] == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
    "ui-layout-css-a11y",
  ]
  for spec in specs_list:
    assert "## Classification Contract" in spec.rubric_markdown
    assert f"## Lens [{spec.lens_id}]" in spec.rubric_markdown
    for other_id in ALL_LENS_IDS:
      if other_id != spec.lens_id:
        assert f"## Lens [{other_id}]" not in spec.rubric_markdown

  bundle = DiffBundle(
    changed_files=["fractal-explorer-ui/src/api.ts", "crates/fractal_server/src/render.rs"],
    file_labels=["fractal-explorer-ui/src/api.ts", "crates/fractal_server/src/render.rs"],
    inline_diff=(
      "diff --git a/fractal-explorer-ui/src/api.ts b/fractal-explorer-ui/src/api.ts\n"
      "+export type X = 1;"
    ),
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
  assert "## User Goal (Product / UX Intent Only)" in ui_prompt
  assert "- Keep explicit api.ts boundary types." in ui_prompt
  assert f"NEVER call `read_file` on `{CHECKLIST_REL_PATH}`" in ui_prompt
  assert "- fractal-explorer-ui/src/settings/controller.ts" in ui_prompt
  assert "- fractal-explorer-ui/src/main.ts" in ui_prompt
  assert (
    "- fractal-explorer-ui/src/api.ts\n" not in ui_prompt.split("## Scoped Neighborhood Files")[1]
  )
  assert "generator.py" not in ui_prompt
  assert "client.worker.ts" not in ui_prompt

  sys_prompt = build_prompt(specs["systems-concurrency-math"], context)
  assert "- crates/fractal_server/src/render/renderer.rs" in sys_prompt
  assert "- fractal-explorer-ui/src/viewport.ts" in sys_prompt
  assert "- fractal-explorer-ui/src/worker/client.worker.ts" in sys_prompt
  assert "controller.ts" not in sys_prompt

  docs_prompt = build_prompt(specs["idioms-tests-docs"], context)
  assert "- README.md" in docs_prompt


def test_malformed_checklist_and_fence_expansion(tmp_path: Path) -> None:
  bad = tmp_path / "checklist.md"
  bad.write_text("# Rubric\n\n## Lens [unknown-lens] — Bad\n1. Nope\n", encoding="utf-8")
  with pytest.raises(ValueError):
    load_lens_specs(["justfile"], checklist_path=bad)

  fenced = wrap_code_fence("code with ```` four backticks", "markdown")
  assert fenced.startswith("`````markdown\n")
  assert fenced.endswith("\n`````")
