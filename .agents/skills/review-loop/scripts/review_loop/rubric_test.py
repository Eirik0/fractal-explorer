"""Tests for dynamic path-routed lens selection, overlays, neighborhoods, and prompts."""

from pathlib import Path

import pytest

from review_loop.git_diff import (
  MAX_INLINE_DIFF_CHARS,
  DiffBundle,
  DiffFileChunk,
  slice_diff_bundle,
)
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
  ".agents/review_overlay.md",
  ".agents/skills/review-loop/SKILL.md",
  CHECKLIST_REL_PATH,
  "crates/app_core/src/cartesian_space.rs",
  "crates/app_engine/src/render.rs",
  "crates/app_engine/src/render/frame.rs",
  "crates/app_server/src/render.rs",
  "crates/app_server/src/render/renderer.rs",
  "web-ui/index.html",
  "web-ui/package.json",
  "web-ui/tsconfig.json",
  "web-ui/src/api.ts",
  "web-ui/src/main.ts",
  "web-ui/src/viewport.ts",
  "web-ui/src/settings/controller.ts",
  "web-ui/src/settings/render.settings.ts",
  "web-ui/src/worker/client.worker.ts",
  "tools/ci/generator.py",
  "tools/launcher/dev.py",
  "tools/tarski/crates/tarski_core/src/lang/css.rs",
]


def _write_demo_project_config(repo_root: Path) -> None:
  (repo_root / ".agents").mkdir(parents=True, exist_ok=True)
  (repo_root / ".agents" / "review_overlay.md").write_text(
    "# Demo Overlay\n\n## systems-concurrency-math\n\n- Audit lock-free ring buffer parity.\n",
    encoding="utf-8",
  )
  (repo_root / "project.toml").write_text(
    '[project]\nname = "demo-app"\n\n'
    "[review]\n"
    'overlay_path = ".agents/review_overlay.md"\n\n'
    '[[review.specialists]]\nid = "systems-concurrency-math"\n'
    "patterns = [\n"
    '  "crates/*/src/**",\n'
    '  "docs/proofs/**",\n'
    '  "web-ui/src/**/api.ts",\n'
    '  "web-ui/src/**/viewport.ts",\n'
    '  "web-ui/src/worker/**",\n'
    '  "tools/launcher/**",\n'
    "]\n\n"
    '[[review.specialists]]\nid = "ui-layout-css-a11y"\n'
    'exclude_patterns = ["web-ui/src/worker/**"]\n'
    "patterns = [\n"
    '  "docs/style/04_typescript_html_css.md",\n'
    '  "web-ui/**/*.html",\n'
    '  "web-ui/**/vite.config.ts",\n'
    '  "web-ui/src/**",\n'
    "]\n",
    encoding="utf-8",
  )


def test_dynamic_routing_activates_only_matching_domain_specialists(tmp_path: Path) -> None:
  _write_demo_project_config(tmp_path)
  assert select_active_lens_ids(
    ["web-ui/src/style.css", ".cspell.json", "README.md"],
    repo_root=tmp_path,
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
      "web-ui/tsconfig.json",
    ],
    repo_root=tmp_path,
  ) == ["simplification-architecture", "idioms-tests-docs", "ci-build-tooling"]
  assert select_active_lens_ids(
    ["crates\\app_core\\src\\cartesian_space.rs"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    ["web-ui/src/worker/client.worker.ts"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(["tools/launcher/dev.py"], repo_root=tmp_path) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    [".oxlintrc.json", ".agents/skills/review-loop/SKILL.md"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(
    ["crates/app_engine/src/render/frame.rs", "web-ui/src/settings/overlay.settings.ts"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(["web-ui/src/viewport.ts"], repo_root=tmp_path) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(["web-ui/src/api.ts"], repo_root=tmp_path) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(
    ["docs/proofs/math_01_ieee754_and_kernels.md"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    ["docs/style/01_architecture_and_strata.md"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(
    ["docs/style/04_typescript_html_css.md"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ui-layout-css-a11y",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(
    ["tools/tarski/crates/tarski_core/src/lang/css.rs", "project.toml", "tarski.toml"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ci-build-tooling",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(
    ["tools/vscode-tarski/src/extension.ts"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ci-build-tooling",
    "linters-agentic-meta",
  ]
  assert select_active_lens_ids(["README.md", ".cspell.json"], repo_root=tmp_path) == [
    "simplification-architecture",
    "idioms-tests-docs",
  ]
  assert select_active_lens_ids(
    ["web-ui/src/core_worker/frame_decoder.ts"],
    repo_root=tmp_path,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ui-layout-css-a11y",
  ]
  default_root = tmp_path / "default_only"
  default_root.mkdir()
  assert select_active_lens_ids(
    [
      "web-ui/src/core_worker/frame_decoder.ts",
      "web-ui/src/server/client.ts",
      "web-ui/src/server/workers/client.ts",
      "web-ui/src/web/workers/presenter.ts",
    ],
    repo_root=default_root,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    ["web-ui/src/web/workers/compute.ts"],
    repo_root=default_root,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    ["web-ui/src/core_dom/settings/controller.ts"],
    repo_root=default_root,
  ) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ui-layout-css-a11y",
  ]
  assert select_active_lens_ids(["web-ui/vite_config.ts"], repo_root=default_root) == [
    "simplification-architecture",
    "idioms-tests-docs",
    "ci-build-tooling",
  ]


def test_live_checklist_slicing_overlay_merge_and_scoped_neighborhood(tmp_path: Path) -> None:
  live_all = load_lens_specs(["justfile", "docs/proofs/math_01_ieee754_and_kernels.md"])
  assert any("Project-Specific Domain Checks" in spec.rubric_markdown for spec in live_all)

  _write_demo_project_config(tmp_path)
  specs_list = load_lens_specs(
    ["crates/app_engine/src/render/frame.rs", "web-ui/src/style.css"],
    repo_root=tmp_path,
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
    changed_files=["web-ui/src/api.ts", "crates/app_server/src/render.rs"],
    file_labels=["web-ui/src/api.ts", "crates/app_server/src/render.rs"],
    inline_diff="diff --git a/web-ui/src/api.ts b/web-ui/src/api.ts\n+export type X = 1;",
    omitted_files=[],
  )
  context = ReviewContext(
    diff_bundle=bundle,
    tracked_files=TRACKED_SAMPLE,
    user_goal="Keep wire contracts minimal.",
    prior_fixes="",
    approved_decisions="- Keep explicit api.ts boundary types.",
  )
  specs = {spec.lens_id: spec for spec in load_lens_specs(bundle.changed_files, repo_root=tmp_path)}

  ui_prompt = build_prompt(specs["ui-layout-css-a11y"], context, repo_root=tmp_path)
  assert "reviewer for `demo-app`." in ui_prompt
  assert "## User Goal (Product / UX Intent Only)" in ui_prompt
  assert "- Keep explicit api.ts boundary types." in ui_prompt
  assert f"NEVER call `read_file` on `{CHECKLIST_REL_PATH}`" in ui_prompt
  assert ".agents/review_overlay.md" not in ui_prompt.split("## Scoped Neighborhood Files")[1]
  assert "- web-ui/src/settings/controller.ts" in ui_prompt
  assert "- web-ui/src/main.ts" in ui_prompt
  assert "- web-ui/src/api.ts\n" not in ui_prompt.split("## Scoped Neighborhood Files")[1]
  assert "generator.py" not in ui_prompt
  assert "client.worker.ts" not in ui_prompt

  sys_prompt = build_prompt(specs["systems-concurrency-math"], context, repo_root=tmp_path)
  assert "Audit lock-free ring buffer parity." in sys_prompt
  assert "- crates/app_server/src/render/renderer.rs" in sys_prompt
  assert "- web-ui/src/viewport.ts" in sys_prompt
  assert "- web-ui/src/worker/client.worker.ts" in sys_prompt
  assert "controller.ts" not in sys_prompt

  docs_prompt = build_prompt(specs["idioms-tests-docs"], context, repo_root=tmp_path)
  assert "- README.md" in docs_prompt


def test_malformed_checklist_overlay_and_fence_expansion(tmp_path: Path) -> None:
  bad = tmp_path / "checklist.md"
  bad.write_text("# Rubric\n\n## Lens [unknown-lens] — Bad\n1. Nope\n", encoding="utf-8")
  with pytest.raises(ValueError):
    load_lens_specs(["justfile"], checklist_path=bad, repo_root=tmp_path)

  bad_overlay = tmp_path / "bad_overlay.md"
  bad_overlay.write_text("## invalid-lens-id\n- Bad\n", encoding="utf-8")
  with pytest.raises(ValueError, match="Unknown lens section"):
    load_lens_specs(["justfile"], repo_root=tmp_path, overlay_path=bad_overlay)

  fenced = wrap_code_fence("code with ```` four backticks", "markdown")
  assert fenced.startswith("`````markdown\n")
  assert fenced.endswith("\n`````")


def test_round2_slices_diff_reclaims_budget_prunes_omitted_and_scopes_neighborhood(
  tmp_path: Path,
) -> None:
  _write_demo_project_config(tmp_path)
  settled_big = (
    "diff --git a/crates/app_core/src/aaa_settled.rs b/crates/app_core/src/aaa_settled.rs\n"
    + ("+const SETTLED: u32 = 1;\n" * 2_400)
  )
  settled_ui = (
    "diff --git a/web-ui/src/settings/controller.ts b/web-ui/src/settings/controller.ts\n"
    "+export const settledUi = true;"
  )
  focused_fix = (
    "diff --git a/crates/app_core/src/zzz_fix.rs b/crates/app_core/src/zzz_fix.rs\n"
    "+pub fn focused_fix_symbol() -> u32 { 42 }\n" + ("+const PAD: u32 = 0;\n" * 500)
  )
  assert len(settled_big) + len(focused_fix) > MAX_INLINE_DIFF_CHARS
  assert len(focused_fix) < MAX_INLINE_DIFF_CHARS

  bundle = DiffBundle(
    changed_files=[
      "crates/app_core/src/aaa_settled.rs",
      "crates/app_core/src/zzz_fix.rs",
      "web-ui/src/settings/controller.ts",
    ],
    file_labels=[
      "crates/app_core/src/aaa_settled.rs",
      "crates/app_core/src/zzz_fix.rs",
      "web-ui/src/settings/controller.ts",
    ],
    inline_diff=settled_big,
    omitted_files=[
      "crates/app_core/src/zzz_fix.rs",
      "web-ui/src/settings/controller.ts",
    ],
    file_chunks=(
      DiffFileChunk("crates/app_core/src/aaa_settled.rs", settled_big),
      DiffFileChunk("crates/app_core/src/zzz_fix.rs", focused_fix),
      DiffFileChunk("web-ui/src/settings/controller.ts", settled_ui),
    ),
  )
  context = ReviewContext(
    diff_bundle=bundle,
    tracked_files=[
      *TRACKED_SAMPLE,
      "crates/app_core/src/untouched_caller.rs",
      "crates/app_core/src/zzz_fix.rs",
    ],
    user_goal="Keep core fixes minimal.",
    prior_fixes="Tightened zzz_fix logic.",
    omitted_summaries={
      "crates/app_core/src/zzz_fix.rs": "crates/app_core/src/zzz_fix.rs [prod, +501/-0]",
      "web-ui/src/settings/controller.ts": "web-ui/src/settings/controller.ts [prod, +1/-0]",
    },
    round2_focus_files=(
      "crates/app_core/src/zzz_fix.rs",
      "crates/app_core/src/untouched_caller.rs",
    ),
  )
  specs = {
    spec.lens_id: spec for spec in load_lens_specs(context.round2_focus_files, repo_root=tmp_path)
  }
  prompt = build_prompt(specs["idioms-tests-docs"], context, repo_root=tmp_path)

  touched_block = prompt.split("## Touched Files (3)\n", 1)[1].split("\n## ", 1)[0]
  assert "- crates/app_core/src/aaa_settled.rs" in touched_block
  assert "- crates/app_core/src/zzz_fix.rs" in touched_block
  assert "- web-ui/src/settings/controller.ts" in touched_block

  assert "## Files Omitted from Inline Diff" not in prompt

  diff_section = prompt.split("## Unified Diff\n", 1)[1].split("\n## Scoped Neighborhood", 1)[0]
  assert "Round 2 focus slice" in diff_section
  assert "focused_fix_symbol" in diff_section
  assert "aaa_settled.rs" not in diff_section
  assert "settledUi" not in diff_section

  neighborhood_block = prompt.split("## Scoped Neighborhood Files", 1)[1]
  assert "- crates/app_core/src/cartesian_space.rs" in neighborhood_block
  assert "- crates/app_core/src/untouched_caller.rs" not in neighborhood_block
  assert "render.settings.ts" not in neighborhood_block
  assert "README.md" not in neighborhood_block


def test_round2_slice_handles_focus_overflow_oversized_untracked_and_empty_hunks(
  tmp_path: Path,
) -> None:
  half_budget = (MAX_INLINE_DIFF_CHARS // 2) + 5_000
  focus_a = "diff --git a/crates/a.rs b/crates/a.rs\n+" + ("a" * half_budget)
  focus_b = "diff --git a/crates/b.rs b/crates/b.rs\n+" + ("b" * half_budget)
  settled_huge = "diff --git a/crates/settled.rs b/crates/settled.rs\n+" + ("s" * half_budget)
  tracked_with_marker = (
    "diff --git a/crates/marker_text.rs b/crates/marker_text.rs\n"
    '+const NOTE: &str = "foo; inspect via read_file)";'
  )
  untracked_stub = (
    "diff --git a/crates/giant_new.rs b/crates/giant_new.rs\n"
    "new file (120000 bytes > 100000; inspect via read_file)"
  )
  bundle = DiffBundle(
    changed_files=[
      "crates/a.rs",
      "crates/b.rs",
      "crates/giant_new.rs",
      "crates/marker_text.rs",
      "crates/settled.rs",
    ],
    file_labels=[
      "crates/a.rs",
      "crates/b.rs",
      "crates/giant_new.rs (untracked)",
      "crates/marker_text.rs",
      "crates/settled.rs",
    ],
    inline_diff=focus_a,
    omitted_files=[
      "crates/b.rs",
      "crates/giant_new.rs",
      "crates/marker_text.rs",
      "crates/settled.rs",
    ],
    file_chunks=(
      DiffFileChunk("crates/a.rs", focus_a),
      DiffFileChunk("crates/b.rs", focus_b),
      DiffFileChunk("crates/giant_new.rs", untracked_stub, pre_omitted=True),
      DiffFileChunk("crates/marker_text.rs", tracked_with_marker),
      DiffFileChunk("crates/settled.rs", settled_huge),
    ),
  )

  sliced = slice_diff_bundle(
    bundle,
    ("crates/a.rs", "crates/b.rs", "crates/giant_new.rs", "crates/marker_text.rs"),
  )
  assert sliced.is_focus_sliced is True
  assert sliced.focused_chunk_count == 4
  assert "crates/a.rs" in sliced.inline_diff
  assert "crates/marker_text.rs" in sliced.inline_diff
  assert "crates/settled.rs" not in sliced.inline_diff
  assert sliced.omitted_files == ("crates/giant_new.rs", "crates/b.rs")

  empty_hunk_slice = slice_diff_bundle(bundle, ("crates/reverted_to_base.rs",))
  assert empty_hunk_slice.is_focus_sliced is True
  assert empty_hunk_slice.inline_diff == ""
  assert empty_hunk_slice.omitted_files == ()

  context = ReviewContext(
    diff_bundle=bundle,
    tracked_files=[],
    user_goal="Verify empty hunk note.",
    prior_fixes="Reverted experimental file.",
    round2_focus_files=("crates/reverted_to_base.rs",),
  )
  spec = load_lens_specs(context.round2_focus_files, repo_root=tmp_path)[0]
  empty_prompt = build_prompt(spec, context, repo_root=tmp_path)
  assert "No diff hunks in Round 2 focus files" in empty_prompt
  assert "## Files Omitted from Inline Diff" not in empty_prompt
