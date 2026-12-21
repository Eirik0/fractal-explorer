"""Tests for 1+1+4 orthogonal lens routing, domain/prod-only diffs, read budgets, and prompts."""

from pathlib import Path

import pytest

from review_loop.git_diff import (
  DEFAULT_REPO_ROOT,
  LOCKFILE_NAMES,
  MAX_INLINE_DIFF_CHARS,
  DiffBundle,
  DiffFileChunk,
  run_git,
)
from review_loop.rubric import (
  ALL_LENS_IDS,
  BASE_TACTICAL_READ_BUDGET,
  CHECKLIST_REL_PATH,
  SPECIALIST_LENS_IDS,
  SUBTRACTIVE_BASE_READ_BUDGET,
  ReviewContext,
  build_prompt,
  load_lens_specs,
  partition_diff_for_lens,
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
  "crates/app_core/src/cartesian_space_test.rs",
  "crates/app_engine/src/render.rs",
  "crates/app_engine/src/render/frame.rs",
  "crates/app_server/src/render.rs",
  "crates/app_server/src/render/renderer.rs",
  "web-ui/index.html",
  "web-ui/package.json",
  "web-ui/src/core_dom/main.ts",
  "web-ui/src/core_dom/settings/controller.ts",
  "web-ui/src/core_dom/style.css",
  "web-ui/src/core_worker/frame_decoder.ts",
  "web-ui/src/server/main.ts",
  "web-ui/src/server/workers/client.ts",
  "web-ui/src/web/main.ts",
  "web-ui/src/web/runtime/wasm_memory.ts",
  "web-ui/src/web/workers/compute.ts",
  "web-ui/vite_config.ts",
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
    '  "crates/**",\n'
    '  "docs/proofs/**",\n'
    '  "tools/launcher/**",\n'
    '  "web-ui/src/core_worker/**",\n'
    '  "web-ui/src/server/workers/**",\n'
    '  "web-ui/src/web/runtime/**",\n'
    '  "web-ui/src/web/workers/**",\n'
    "]\n\n"
    '[[review.specialists]]\nid = "ui-layout-css-a11y"\n'
    "patterns = [\n"
    '  "web-ui/**/*.css",\n'
    '  "web-ui/**/*.html",\n'
    '  "web-ui/src/core_dom/**",\n'
    '  "web-ui/src/server/main.ts",\n'
    '  "web-ui/src/web/main.ts",\n'
    "]\n\n"
    '[[review.specialists]]\nid = "ci-build-packaging"\n'
    "patterns = [\n"
    '  ".github/**",\n'
    '  "Cargo.toml",\n'
    '  "deny.toml",\n'
    '  "justfile",\n'
    '  "knip.json",\n'
    '  "mise.lock",\n'
    '  "mise.toml",\n'
    '  "package.json",\n'
    '  "project.toml",\n'
    '  "pyproject.toml",\n'
    '  "rust-toolchain.toml",\n'
    '  "tools/ci/**",\n'
    '  "tools/tasks/**",\n'
    '  "web-ui/vite_config*.ts",\n'
    "]\n\n"
    '[[review.specialists]]\nid = "analyzers-and-agentic"\n'
    "patterns = [\n"
    '  ".agents/**",\n'
    '  "tarski.toml",\n'
    '  "tarski_waivers.toml",\n'
    '  "tools/tarski/**",\n'
    '  "tools/vscode-tarski/**",\n'
    "]\n",
    encoding="utf-8",
  )


def test_dynamic_routing_activates_orthogonal_lenses_and_skips_subtractive_on_tests_or_docs(
  tmp_path: Path,
) -> None:
  _write_demo_project_config(tmp_path)
  assert select_active_lens_ids(
    ["web-ui/src/core_dom/style.css", "README.md"],
    repo_root=tmp_path,
  ) == ["core-correctness-and-verification", "subtractive-simplification", "ui-layout-css-a11y"]
  assert select_active_lens_ids(
    [".github/ci.toml", "tools/ci/generator.py", "justfile", "pyproject.toml", "project.toml"],
    repo_root=tmp_path,
  ) == ["core-correctness-and-verification", "subtractive-simplification", "ci-build-packaging"]
  assert select_active_lens_ids(
    [
      "crates\\app_core\\src\\cartesian_space.rs",
      "docs/proofs/math_01.md",
      "tools/launcher/dev.py",
    ],
    repo_root=tmp_path,
  ) == [
    "core-correctness-and-verification",
    "subtractive-simplification",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    ["web-ui/src/core_worker/frame_decoder.ts", "web-ui/src/web/workers/compute.ts"],
    repo_root=tmp_path,
  ) == [
    "core-correctness-and-verification",
    "subtractive-simplification",
    "systems-concurrency-math",
  ]
  assert select_active_lens_ids(
    ["tools/tarski/crates/tarski_core/src/lang/css.rs", "tarski.toml", ".agents/skills/a/SKILL.md"],
    repo_root=tmp_path,
  ) == ["core-correctness-and-verification", "subtractive-simplification", "analyzers-and-agentic"]
  assert select_active_lens_ids(
    ["tools/vscode-tarski/src/extension.ts"],
    repo_root=tmp_path,
  ) == ["core-correctness-and-verification", "subtractive-simplification", "analyzers-and-agentic"]

  # Passive docs and dictionaries skip subtractive-simplification and all specialists.
  assert select_active_lens_ids(
    [
      "README.md",
      "tools/dictionaries/domain.txt",
      "docs/notes.txt",
      "docs/style/01_architecture_and_strata.md",
      "docs/style/03_rust.md",
      "docs/style/04_typescript_html_css.md",
      "docs/style/05_python_and_tooling.md",
    ],
    repo_root=tmp_path,
  ) == ["core-correctness-and-verification"]

  # Test-only diffs skip subtractive-simplification while still activating domain specialists.
  assert select_active_lens_ids(
    ["crates/app_core/src/space_test.rs", "tools/ci/config_test.py"],
    repo_root=tmp_path,
  ) == [
    "core-correctness-and-verification",
    "systems-concurrency-math",
    "ci-build-packaging",
  ]

  default_root = tmp_path / "default_only"
  default_root.mkdir()
  assert select_active_lens_ids(["AGENTS.md"], repo_root=default_root) == [
    "core-correctness-and-verification",
    "analyzers-and-agentic",
  ]
  assert select_active_lens_ids(["web-ui/vite_config.ts"], repo_root=default_root) == [
    "core-correctness-and-verification",
    "subtractive-simplification",
    "ci-build-packaging",
  ]
  assert select_active_lens_ids(["web-ui/src/server/main.ts"], repo_root=default_root) == [
    "core-correctness-and-verification",
    "subtractive-simplification",
    "ui-layout-css-a11y",
  ]


@pytest.mark.live_repo
def test_live_repo_specialist_rules_have_zero_pairwise_path_overlap(tmp_path: Path) -> None:
  tracked = [line for line in run_git(DEFAULT_REPO_ROOT, "ls-files", "-z").split("\0") if line]
  assert tracked
  for root in (DEFAULT_REPO_ROOT, tmp_path):
    overlaps = {
      path: matched
      for path in tracked
      if len(
        matched := [
          lens_id
          for lens_id in select_active_lens_ids([path], repo_root=root)
          if lens_id in SPECIALIST_LENS_IDS
        ]
      )
      > 1
    }
    assert overlaps == {}

  passive_non_specialist_prefixes = ("docs/plans/", "docs/style/", "tools/dictionaries/")
  unmatched_live = [
    path
    for path in tracked
    if Path(path).name not in LOCKFILE_NAMES
    and path != "README.md"
    and not path.startswith(passive_non_specialist_prefixes)
    and not [
      lens_id
      for lens_id in select_active_lens_ids([path], repo_root=DEFAULT_REPO_ROOT)
      if lens_id in SPECIALIST_LENS_IDS
    ]
  ]
  assert unmatched_live == []

  assert select_active_lens_ids(["AGENTS.md"], repo_root=DEFAULT_REPO_ROOT) == [
    "core-correctness-and-verification",
    "analyzers-and-agentic",
  ]

  ui_configs = [
    path for path in tracked if path.endswith(("-ui/package.json", "-ui/tsconfig.json"))
  ]
  for cfg_path in (
    "tsconfig.base.json",
    ".oxlintrc.json",
    ".ruff.toml",
    ".clippy.toml",
    *ui_configs,
  ):
    assert select_active_lens_ids([cfg_path], repo_root=DEFAULT_REPO_ROOT) == [
      "core-correctness-and-verification",
      "subtractive-simplification",
      "ci-build-packaging",
    ]
  assert select_active_lens_ids(["conftest.py"], repo_root=DEFAULT_REPO_ROOT) == [
    "core-correctness-and-verification",
    "ci-build-packaging",
  ]

  bad_repo = tmp_path / "unknown_specialist"
  bad_repo.mkdir()
  (bad_repo / "project.toml").write_text(
    '[[review.specialists]]\nid = "nonexistent-lens"\npatterns = ["**/*.rs"]\n',
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match="Unknown specialist id 'nonexistent-lens'"):
    select_active_lens_ids(["src/lib.rs"], repo_root=bad_repo)


@pytest.mark.live_repo
def test_live_checklist_slicing_overlay_merge_and_scoped_neighborhood(tmp_path: Path) -> None:
  live_all = load_lens_specs(["justfile", "docs/proofs/math_01_ieee754_and_kernels.md"])
  assert any("Project-Specific Domain Checks" in spec.rubric_markdown for spec in live_all)

  _write_demo_project_config(tmp_path)
  specs_list = load_lens_specs(
    ["crates/app_engine/src/render/frame.rs", "web-ui/src/core_dom/style.css"],
    repo_root=tmp_path,
  )
  assert [spec.lens_id for spec in specs_list] == [
    "core-correctness-and-verification",
    "subtractive-simplification",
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
    changed_files=[
      "web-ui/src/core_dom/style.css",
      "crates/app_core/src/space.rs",
      "crates/app_core/src/space_test.rs",
    ],
    file_labels=[
      "web-ui/src/core_dom/style.css",
      "crates/app_core/src/space.rs",
      "crates/app_core/src/space_test.rs",
    ],
    inline_diff="",
    omitted_files=[],
    file_chunks=(
      DiffFileChunk(
        "crates/app_core/src/space.rs",
        "diff --git a/crates/app_core/src/space.rs b/crates/app_core/src/space.rs\n+fn r() {}",
      ),
      DiffFileChunk(
        "web-ui/src/core_dom/style.css",
        "diff --git a/web-ui/src/core_dom/style.css b/web-ui/src/core_dom/style.css\n+.a {}",
      ),
      DiffFileChunk(
        "crates/app_core/src/space_test.rs",
        "diff --git a/crates/app_core/src/space_test.rs b/crates/app_core/src/space_test.rs\n"
        "+fn t() {}",
      ),
    ),
  )
  context = ReviewContext(
    diff_bundle=bundle,
    tracked_files=TRACKED_SAMPLE,
    user_goal="Keep wire contracts minimal.",
    prior_fixes="",
    approved_decisions="- Keep explicit boundary types.",
  )
  specs = {spec.lens_id: spec for spec in load_lens_specs(bundle.changed_files, repo_root=tmp_path)}

  ui_prompt = build_prompt(specs["ui-layout-css-a11y"], context, repo_root=tmp_path)
  assert "reviewer for `demo-app`." in ui_prompt
  assert f"Hard `read_file` budget: `<= {BASE_TACTICAL_READ_BUDGET}` calls" in ui_prompt
  assert "Batch independent `read_file` calls in parallel" in ui_prompt
  assert "Keep `search_web` <= 3 calls" in ui_prompt
  assert f"NEVER call `read_file` on `{CHECKLIST_REL_PATH}`" in ui_prompt
  assert ".agents/review_overlay.md" not in ui_prompt.split("## Scoped Neighborhood Files")[1]
  assert "- web-ui/src/core_dom/settings/controller.ts" in ui_prompt
  assert "out-of-domain touched paths (2):" in ui_prompt
  assert "+fn r() {}" not in ui_prompt.split("## Unified Diff", 1)[1]
  assert "+.a {}" in ui_prompt.split("## Unified Diff", 1)[1]
  assert "generator.py" not in ui_prompt

  sub_prompt = build_prompt(specs["subtractive-simplification"], context, repo_root=tmp_path)
  assert f"Hard `read_file` budget: `<= {SUBTRACTIVE_BASE_READ_BUDGET}` calls" in sub_prompt
  assert "out-of-domain touched paths (1): crates/app_core/src/space_test.rs" in sub_prompt
  assert "+fn r() {}" in sub_prompt.split("## Unified Diff", 1)[1]
  assert "+.a {}" in sub_prompt.split("## Unified Diff", 1)[1]
  assert "+fn t() {}" not in sub_prompt.split("## Unified Diff", 1)[1]
  sub_neighbors = sub_prompt.split("## Scoped Neighborhood Files", 1)[1]
  assert "- crates/app_core/src/cartesian_space.rs" in sub_neighbors
  assert "cartesian_space_test.rs" not in sub_neighbors

  sys_prompt = build_prompt(specs["systems-concurrency-math"], context, repo_root=tmp_path)
  assert "Audit lock-free ring buffer parity." in sys_prompt
  assert "+fn r() {}" in sys_prompt.split("## Unified Diff", 1)[1]
  assert "+fn t() {}" in sys_prompt.split("## Unified Diff", 1)[1]
  assert "+.a {}" not in sys_prompt.split("## Unified Diff", 1)[1]
  assert "controller.ts" not in sys_prompt

  core_prompt = build_prompt(
    specs["core-correctness-and-verification"], context, repo_root=tmp_path
  )
  assert "- README.md" in core_prompt
  assert "+fn r() {}" in core_prompt.split("## Unified Diff", 1)[1]
  assert "+.a {}" in core_prompt.split("## Unified Diff", 1)[1]
  assert "+fn t() {}" in core_prompt.split("## Unified Diff", 1)[1]


def test_per_lens_65kb_domain_partitioning_and_uncapped_read_budget_scaling(
  tmp_path: Path,
) -> None:
  _write_demo_project_config(tmp_path)
  big_rust = "diff --git a/crates/a.rs b/crates/a.rs\n+" + ("r" * 58_000)
  med_ui = "diff --git a/web-ui/src/core_dom/a.css b/web-ui/src/core_dom/a.css\n+" + ("u" * 30_000)
  med_ci = "diff --git a/tools/ci/a.py b/tools/ci/a.py\n+" + ("c" * 30_000)
  big_test = "diff --git a/crates/a_test.rs b/crates/a_test.rs\n+" + ("t" * 30_000)
  assert len(big_rust) + len(med_ui) > MAX_INLINE_DIFF_CHARS

  bundle = DiffBundle(
    changed_files=["crates/a.rs", "web-ui/src/core_dom/a.css", "tools/ci/a.py", "crates/a_test.rs"],
    file_labels=["crates/a.rs", "web-ui/src/core_dom/a.css", "tools/ci/a.py", "crates/a_test.rs"],
    inline_diff=big_rust,
    omitted_files=["web-ui/src/core_dom/a.css", "tools/ci/a.py", "crates/a_test.rs"],
    file_chunks=(
      DiffFileChunk("crates/a.rs", big_rust),
      DiffFileChunk("web-ui/src/core_dom/a.css", med_ui),
      DiffFileChunk("tools/ci/a.py", med_ci),
      DiffFileChunk("crates/a_test.rs", big_test),
    ),
  )
  specs = {spec.lens_id: spec for spec in load_lens_specs(bundle.changed_files, repo_root=tmp_path)}

  core_slice = partition_diff_for_lens(
    specs["core-correctness-and-verification"], bundle, repo_root=tmp_path
  )
  assert core_slice.omitted_files == (
    "web-ui/src/core_dom/a.css",
    "tools/ci/a.py",
    "crates/a_test.rs",
  )

  sub_slice = partition_diff_for_lens(
    specs["subtractive-simplification"], bundle, repo_root=tmp_path
  )
  assert sub_slice.omitted_files == ("web-ui/src/core_dom/a.css", "tools/ci/a.py")
  assert sub_slice.out_of_domain_files == ("crates/a_test.rs",)

  ui_slice = partition_diff_for_lens(specs["ui-layout-css-a11y"], bundle, repo_root=tmp_path)
  assert ui_slice.omitted_files == ()
  assert "web-ui/src/core_dom/a.css" in ui_slice.inline_diff
  assert "crates/a.rs" not in ui_slice.inline_diff
  assert ui_slice.out_of_domain_files == ("crates/a.rs", "tools/ci/a.py", "crates/a_test.rs")

  ci_slice = partition_diff_for_lens(specs["ci-build-packaging"], bundle, repo_root=tmp_path)
  assert ci_slice.omitted_files == ()
  assert "tools/ci/a.py" in ci_slice.inline_diff
  assert ci_slice.out_of_domain_files == (
    "crates/a.rs",
    "web-ui/src/core_dom/a.css",
    "crates/a_test.rs",
  )

  # Large single-domain refactor: 25 omitted files -> read_file <= 45 (and 12 + 25 = 37 on sub).
  overflow_chunks = tuple(
    DiffFileChunk(f"crates/f{idx:02d}.rs", f"diff --git a/crates/f{idx:02d}.rs\n+" + ("x" * 10_000))
    for idx in range(31)
  )
  big_domain_bundle = DiffBundle(
    changed_files=[chunk.path for chunk in overflow_chunks],
    file_labels=[chunk.path for chunk in overflow_chunks],
    inline_diff="",
    omitted_files=[],
    file_chunks=overflow_chunks,
  )
  big_specs = {
    spec.lens_id: spec
    for spec in load_lens_specs(big_domain_bundle.changed_files, repo_root=tmp_path)
  }
  sys_spec = big_specs["systems-concurrency-math"]
  sys_slice = partition_diff_for_lens(sys_spec, big_domain_bundle, repo_root=tmp_path)
  assert len(sys_slice.omitted_files) == 25
  empty_ctx = ReviewContext(
    diff_bundle=big_domain_bundle,
    tracked_files=[],
    user_goal="Refactor crate.",
    prior_fixes="",
  )
  sys_prompt = build_prompt(sys_spec, empty_ctx, repo_root=tmp_path)
  assert f"Hard `read_file` budget: `<= {BASE_TACTICAL_READ_BUDGET + 25}` calls" in sys_prompt
  sub_big_prompt = build_prompt(
    big_specs["subtractive-simplification"], empty_ctx, repo_root=tmp_path
  )
  assert (
    f"Hard `read_file` budget: `<= {SUBTRACTIVE_BASE_READ_BUDGET + 25}` calls" in sub_big_prompt
  )


def test_malformed_checklist_overlay_fence_and_round2_exact_delta_prompt(tmp_path: Path) -> None:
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

  _write_demo_project_config(tmp_path)
  focused_fix = (
    "diff --git a/crates/app_core/src/zzz_fix.rs b/crates/app_core/src/zzz_fix.rs\n"
    "+pub fn focused_fix_symbol() -> u32 { 42 }\n"
  )
  bundle = DiffBundle(
    changed_files=["crates/app_core/src/zzz_fix.rs"],
    file_labels=["crates/app_core/src/zzz_fix.rs"],
    inline_diff=focused_fix,
    omitted_files=[],
    file_chunks=(DiffFileChunk("crates/app_core/src/zzz_fix.rs", focused_fix),),
  )
  context = ReviewContext(
    diff_bundle=bundle,
    tracked_files=[*TRACKED_SAMPLE, "crates/app_core/src/zzz_fix.rs"],
    user_goal="Keep core fixes minimal.",
    prior_fixes="Tightened zzz_fix logic.",
    is_pass2_exact_delta=True,
  )
  spec = load_lens_specs(bundle.changed_files, repo_root=tmp_path)[0]
  prompt = build_prompt(spec, context, repo_root=tmp_path)
  assert "Round 2 exact Pass-1 -> Pass-2 delta diff" in prompt
  assert "focused_fix_symbol" in prompt
  neighborhood_block = prompt.split("## Scoped Neighborhood Files", 1)[1]
  assert "- crates/app_core/src/cartesian_space.rs" in neighborhood_block
  assert "README.md" not in neighborhood_block
