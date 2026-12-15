"""Tests for Stage-0 zero-truncation structural digest, review_map, and Pass-2 snapshot diffs."""

from pathlib import Path
from typing import cast

from review_loop.digest import DigestSnapshot, build_structural_digest, compute_pass2_delta
from review_loop.git_diff import MAX_INLINE_DIFF_CHARS, collect_changes
from review_loop.git_test_support import git_commit_all, init_git_repo, run_git_cmd


def _seed_digest_repo(repo: Path) -> None:
  (repo / "project.toml").write_text(
    '[project]\nname = "demo-app"\n\n'
    '[[targets]]\nid = "app-core"\nstratum = "s1"\ncargo_manifest = "crates/app_core/Cargo.toml"\n'
    'paths = ["crates/app_core/**"]\n\n'
    '[[targets]]\nid = "app-state"\nstratum = "s1"\n'
    'cargo_manifest = "crates/app_state/Cargo.toml"\ndeps = ["app-core"]\n'
    'paths = ["crates/app_state/**"]\n\n'
    '[[targets]]\nid = "ui"\nstratum = "s1"\npaths = ["web-ui/**"]\n\n'
    "[review]\n"
    'constant_buckets = ["crates/", "web-ui/"]\n'
    'peer_constant_dirs = ["crates/app_state/", "web-ui/src/settings/"]\n'
    '[[review.roadmaps]]\npath = "docs/plans/milestones.md"\nheading_level = 3\n'
    'heading_prefix = "Milestone "\n'
    '[[review.roadmaps]]\npath = "docs/plans/roadmap.md"\nheading_level = 2\n'
    'heading_prefix = "Phase "\n'
    '[[contracts]]\noutput = "web-ui/src/protocol_api.ts"\n'
    'sources = ["crates/app_state/src/wire.rs"]\n',
    encoding="utf-8",
  )
  plans_dir = repo / "docs" / "plans"
  plans_dir.mkdir(parents=True)
  (plans_dir / "roadmap.md").write_text(
    "# Roadmap\n\n## Phase 2 — Workspace Split\n### Phase 2a — Done\n"
    "- [x] Done item\n  indented detail\n\n"
    "### Phase 2b — Active\n- [ ] Split UI\n\n## Phase 3 — Wasm PWA\n- [ ] Ship Wasm\n",
    encoding="utf-8",
  )
  (plans_dir / "milestones.md").write_text(
    "# Milestones\n\n### Milestone SG-1 — Done\n- [x] Toolchains\n\n"
    "### Milestone SG-2 — Repo Lint\n- [x] SG-2a 100-col\n"
    "  - Expanded TOML inline tables\n- [ ] SG-2b docs and repo-lint\n",
    encoding="utf-8",
  )
  wf_dir = repo / ".github" / "workflows"
  wf_dir.mkdir(parents=True)
  (wf_dir / "ci.yaml").write_text(
    "name: CI\non:\n  pull_request:\n  workflow_dispatch:\n", encoding="utf-8"
  )
  (wf_dir / "release.yaml").write_text(
    "name: Release\non:\n  push:\njobs:\n  b:\n    steps:\n      - run: cargo build --release\n",
    encoding="utf-8",
  )
  wire_dir = repo / "crates" / "app_state" / "src"
  wire_dir.mkdir(parents=True)
  (wire_dir / "wire.rs").write_text("pub const MAX_COLOR_STEPS: u32 = 4096;\n", encoding="utf-8")
  ui_set = repo / "web-ui" / "src" / "settings"
  ui_set.mkdir(parents=True)
  (ui_set / "color.settings.ts").write_text("const MAX_COLOR_STEPS = 1000;\n", encoding="utf-8")
  for idx in range(6):
    base_body = "\n".join(f"pub fn keep_{idx}_{j}() -> u32 {{ {j} }}" for j in range(16))
    (repo / f"m{idx}.rs").write_text(f"{base_body}\n", encoding="utf-8")
  git_commit_all(repo, "initial")

  run_git_cmd(repo, "switch", "-c", "feature-branch")
  sub = repo / "crates" / "app_core" / "src"
  sub.mkdir(parents=True)
  for idx in range(6):
    run_git_cmd(repo, "mv", f"m{idx}.rs", f"crates/app_core/src/m{idx}.rs")
    base_body = "\n".join(f"pub fn keep_{idx}_{j}() -> u32 {{ {j} }}" for j in range(16))
    extra = "\n".join(f"pub fn extra_{idx}_{k}(&mut self) {{}}" for k in range(10))
    (sub / f"m{idx}.rs").write_text(
      f'#[expect(clippy::suboptimal_flops, reason = "ok")]\n{base_body}\n{extra}\n',
      encoding="utf-8",
    )
  git_commit_all(repo, "Move and mutate files in one impure commit")

  (wire_dir / "wire.rs").write_text(
    "use app_core::Point;\npub const MAX_COLOR_STEPS: u32 = 4096;\n"
    "pub fn parse(cb: impl FnMut() -> bool) {}\n",
    encoding="utf-8",
  )
  big_test_body = (
    "\n".join(["def test_case() -> None:\n  assert True"] * 120)
    + "\n#"
    + ("x" * MAX_INLINE_DIFF_CHARS)
  )
  (repo / "tools_ci_test.py").write_text(
    f"from tools import helper\n{big_test_body}\n", encoding="utf-8"
  )
  (wf_dir / "ci.yaml").write_text("name: CI\non:\n  pull_request:\n", encoding="utf-8")
  git_commit_all(repo, "Update wire, workflows, and large test")


def test_digest_covers_omitted_files_seams_review_map_and_roadmap(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  _seed_digest_repo(repo)

  bundle = collect_changes("main...", repo_root=repo)
  assert "tools_ci_test.py" in bundle.omitted_files
  digest = build_structural_digest(bundle, repo_root=repo)

  assert "tools_ci_test.py" in digest.omitted_summaries
  assert "test" in digest.omitted_summaries["tools_ci_test.py"]
  assert any(row.mixed_move_and_edit for row in digest.commit_seams)
  assert any("[&mut self]" in sig for sig in digest.pub_signature_deltas)
  assert any("[callback]" in sig for sig in digest.pub_signature_deltas)
  assert any("MAX_COLOR_STEPS = 4096" in c for c in digest.peer_constants)
  assert any("MAX_COLOR_STEPS = 1000" in c for c in digest.peer_constants)
  assert any(
    "release.yaml: on=[push] [runs --release build]" in w for w in digest.workflow_triggers
  )
  assert digest.governance_delta.get("rust_expect") == 6
  assert "### Milestone SG-2" in digest.roadmap_horizon
  assert "SG-2b docs and repo-lint" in digest.roadmap_horizon
  assert "Expanded TOML inline tables" not in digest.roadmap_horizon
  assert "Milestone SG-1" not in digest.roadmap_horizon
  assert "## Phase 2" in digest.roadmap_horizon
  assert "### Phase 2b" in digest.roadmap_horizon
  assert "Phase 2a" not in digest.roadmap_horizon
  assert "## Phase 3" in digest.roadmap_horizon
  assert digest.pub_signature_deltas[0].startswith("+ crates/app_core/")
  assert digest.import_edges[0].startswith("[prod] crates/")

  reading_order = cast("list[str]", digest.review_map["reading_order"])
  assert reading_order[0].startswith("crates/app_core/")
  assert reading_order[-1].startswith("tools_ci_test.py")


def test_pass2_snapshot_delta_detects_new_public_signatures_and_suppressions() -> None:
  prior = DigestSnapshot(
    base_rev="a" * 40,
    pub_signatures=("crates/app_core/src/a.rs :: pub fn existing()",),
    suppressions={"rust_expect": 1, "dictionary_entries": -2},
    cross_module_imports=("[prod] crates/app_engine/src/x.rs -> use app_core::Point",),
  )
  current = DigestSnapshot(
    base_rev="a" * 40,
    pub_signatures=(
      "crates/app_core/src/a.rs :: pub fn existing()",
      "crates/app_core/src/cartesian_space.rs :: pub const fn image_size(&self)",
    ),
    suppressions={"rust_expect": 2},
    cross_module_imports=(
      "[prod] crates/app_engine/src/x.rs -> use app_core::Point",
      "[test] crates/app_engine/src/kernel.rs -> use super::orbit::Orbit",
    ),
  )
  delta_md = compute_pass2_delta(current, prior)
  assert "image_size(&self)" in delta_md
  assert "`rust_expect`: `+1`" in delta_md
  assert "`dictionary_entries`: `+2`" in delta_md
  assert "use super::orbit::Orbit" in delta_md
  assert compute_pass2_delta(prior, prior) == ""

  mismatched_head = DigestSnapshot(
    base_rev="b" * 40,
    pub_signatures=("crates/app_core/src/new.rs :: pub fn incremental()",),
    suppressions={"rust_expect": 1},
  )
  assert compute_pass2_delta(mismatched_head, prior, incremental_head=False) == ""
  inc_md = compute_pass2_delta(mismatched_head, prior, incremental_head=True)
  assert "incremental()" in inc_md
  assert "`rust_expect`: `+1`" in inc_md


def test_committed_range_reads_target_revision_loc_instead_of_dirty_worktree(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "mod.rs").write_text("pub fn a() {}\n", encoding="utf-8")
  git_commit_all(repo, "c1")
  (repo / "mod.rs").write_text("pub fn a() {}\npub fn b() {}\npub fn c() {}\n", encoding="utf-8")
  git_commit_all(repo, "c2")
  (repo / "mod.rs").write_text(
    "\n".join(f"pub fn f{i}() {{}}" for i in range(25)) + "\n", encoding="utf-8"
  )
  git_commit_all(repo, "c3")

  bundle = collect_changes("HEAD~2..HEAD~1", repo_root=repo)
  digest = build_structural_digest(
    bundle,
    repo_root=repo,
    prior_snapshot={
      "base_rev": bundle.base_rev,
      "architectural_notes": ["Keep SafeImage size authority."],
    },
  )
  assert digest.file_deltas[0].after_loc == 3
  assert digest.snapshot.architectural_notes == ("Keep SafeImage size authority.",)
  assert digest.review_map["architectural_notes"] == ["Keep SafeImage size authority."]
  round_tripped = DigestSnapshot.from_mapping(digest.snapshot.to_dict())
  assert round_tripped.architectural_notes == ("Keep SafeImage size authority.",)


def test_file_fingerprints_detect_in_place_same_loc_round1_edits(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "lib.rs").write_text("pub const LIMIT: u32 = 1;\n", encoding="utf-8")
  git_commit_all(repo, "init")
  run_git_cmd(repo, "switch", "-c", "in-place-fix")
  (repo / "lib.rs").write_text("pub const LIMIT: u32 = 4;\n", encoding="utf-8")
  git_commit_all(repo, "r1")

  pass1 = build_structural_digest(collect_changes("main...", repo_root=repo), repo_root=repo)
  (repo / "lib.rs").write_text("pub const LIMIT: u32 = 8;\n", encoding="utf-8")
  pass2 = build_structural_digest(
    collect_changes("main...", repo_root=repo),
    repo_root=repo,
    prior_snapshot=pass1.snapshot.to_dict(),
  )
  assert pass1.file_deltas[0].added_lines == pass2.file_deltas[0].added_lines == 1
  assert pass1.file_deltas[0].after_loc == pass2.file_deltas[0].after_loc == 1
  assert pass2.pass2_changed_files == ("lib.rs",)
  assert pass2.pass2_macro_trigger is False
