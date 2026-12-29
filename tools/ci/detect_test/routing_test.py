"""Unit and property tests for tools.ci.detect PR routing, Target-DAG, and CLI outputs."""

import dataclasses
import io
import subprocess
from pathlib import Path, PurePosixPath
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci import config, decoders, detect, git_cli, schema, targets


EXPECTED_FOUNDATION_RUST_JOBS = frozenset(
  {
    "check-spelling",
    "check-format-rust",
    "check-architecture",
    "check-thresholds",
    "check-lint-rust",
    "check-lint-wasm",
    "check-doc-rust",
    "check-lint-rust-ast",
    "check-tests-rust",
    "check-miri",
    "check-deep-native",
    "check-deep-wasm",
    "check-deep-browser",
    "check-mutants",
    "check-bundle",
  }
)
EXPECTED_HOST_RUST_JOBS = EXPECTED_FOUNDATION_RUST_JOBS - {
  "check-lint-wasm",
  "check-miri",
  "check-deep-wasm",
}


def _discover_host_and_foundation_rust_sources() -> tuple[str, str]:
  project_document = decoders.load_toml_object(
    (config.REPO_ROOT / "project.toml").read_text(encoding="utf-8")
  )
  host_packages = cast(
    "list[str]", cast("dict[str, object]", project_document["topology"])["host_packages"]
  )
  host_main = f"{host_packages[0]}/src/main.rs"

  raw_targets = cast("list[dict[str, object]]", project_document["targets"])
  foundation_manifest = next(
    str(entry["cargo_manifest"])
    for entry in raw_targets
    if entry.get("stratum") == "s1"
    and "cargo_manifest" in entry
    and not cast("list[str]", entry.get("deps", []))
  )
  foundation_dir = Path(foundation_manifest).parent.as_posix()
  return host_main, f"{foundation_dir}/src/lib.rs"


def _discover_ui_artifact_prefixes(live_config: schema.CiConfig) -> tuple[str, str]:
  ui_artifact_id = next(
    dep for target in live_config.targets.values() for dep in target.artifact_deps
  )
  ui_target = live_config.targets[ui_artifact_id]
  ui_server_prefix = next(pattern.split("*", 1)[0] for pattern in ui_target.paths if "*" in pattern)
  dep_prefix = (
    live_config.targets[ui_target.deps[0]].paths[0].split("*", 1)[0] if ui_target.deps else ""
  )
  return ui_server_prefix, dep_prefix


def _fake_docs_changed_files(_root: Path, _base: str) -> tuple[str, ...]:
  return ("docs/plans/backlog.md",)


@pytest.mark.live_repo
def test_change_detection_modes_target_dag_propagation_and_git_diff(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  live_config = config.load_config()
  dispatch_plan = detect.evaluate_changes(live_config, "workflow_dispatch", ())
  assert not next(item for item in dispatch_plan.decisions if item.job.id == "check-mutants").run
  assert not next(
    item for item in dispatch_plan.decisions if item.job.id == "check-mutants-tarski"
  ).run
  assert all(lane.run == (not lane.leg.lane.pr_only) for lane in dispatch_plan.lane_decisions)

  infra_plan = detect.evaluate_changes(live_config, "pull_request", (".github/ci.toml",))
  assert all(item.run for item in infra_plan.decisions)
  assert all(lane.run for lane in infra_plan.lane_decisions)

  host_main, foundation_lib = _discover_host_and_foundation_rust_sources()
  for rust_path, expected_jobs in (
    (host_main, EXPECTED_HOST_RUST_JOBS),
    (foundation_lib, EXPECTED_FOUNDATION_RUST_JOBS),
  ):
    rust_plan = detect.evaluate_changes(live_config, "pull_request", (rust_path,))
    scheduled = {item.job.id for item in rust_plan.decisions if item.run}
    assert scheduled == expected_jobs
    assert "check-tarski" not in scheduled
    assert "check-tests-vsix" not in scheduled
    lanes = {lane.leg.yaml_id for lane in rust_plan.lane_decisions if lane.run}
    assert {"tarski", "rust", "rust-windows", "rust-macos"} <= lanes
    assert {"s0-tarski", "s0-tarski-windows", "s0-tarski-macos"}.isdisjoint(lanes)
    summary = detect.render_detection_summary(rust_plan)
    assert f"**{len(expected_jobs)} / {len(live_config.jobs)}** checks" in summary
    assert f"`{rust_path}`" in summary

  vsix_plan = detect.evaluate_changes(
    live_config,
    "pull_request",
    ("tools/vscode-tarski/src/extension.ts",),
  )
  vsix_jobs = {item.job.id for item in vsix_plan.decisions if item.run}
  assert {
    "check-architecture",
    "check-lint-ts",
    "check-lint-ts-ast",
    "check-tests-vsix",
    "check-thresholds",
    "check-types-ts",
  } <= vsix_jobs
  assert {"check-tarski", "check-tests-ui", "check-tests-rust", "check-bundle"}.isdisjoint(
    vsix_jobs
  )
  vsix_lanes = {lane.leg.yaml_id for lane in vsix_plan.lane_decisions if lane.run}
  assert {
    "tarski",
    "node",
    "vsix-windows",
    "vsix-macos",
  } == vsix_lanes

  py_task_plan = detect.evaluate_changes(
    live_config,
    "pull_request",
    ("tools/tasks/clean.py",),
  )
  py_task_jobs = {item.job.id for item in py_task_plan.decisions if item.run}
  assert {
    "check-lint-python",
    "check-lint-python-ast",
    "check-types-python",
    "check-tests-python",
  } <= py_task_jobs
  assert {"check-tarski", "check-lint-ts", "check-bundle"}.isdisjoint(py_task_jobs)
  py_lanes = {lane.leg.yaml_id for lane in py_task_plan.lane_decisions if lane.run}
  assert {
    "tarski",
    "node",
    "python",
    "pytest",
    "pytest-windows",
    "pytest-macos",
  } <= py_lanes
  assert {"s0-tarski", "s0-tarski-windows", "s0-tarski-macos"}.isdisjoint(py_lanes)

  lock_plan = detect.evaluate_changes(live_config, "pull_request", ("Cargo.lock",))
  assert "check-deny" in {item.job.id for item in lock_plan.decisions if item.run}

  recorded_commands: list[list[str]] = []

  def fake_run(command: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    recorded_commands.append(command)
    return subprocess.CompletedProcess(command, 0, "old/a.ts\0new/a.ts\0", "")

  monkeypatch.setattr(git_cli.subprocess, "run", fake_run)
  assert detect.collect_pr_changed_files(config.REPO_ROOT, "main") == ("new/a.ts", "old/a.ts")
  assert Path(recorded_commands[0][0]).is_absolute()
  assert "--no-renames" in recorded_commands[0]
  assert "--end-of-options" in recorded_commands[0]

  with pytest.raises(ValueError, match="Invalid GITHUB_BASE_REF"):
    detect.collect_pr_changed_files(config.REPO_ROOT, "--evil-flag")


@pytest.mark.live_repo
def test_unowned_paths_filtered_dep_propagation_and_ui_artifact_deps() -> None:
  live_config = config.load_config()
  ui_server_prefix, dep_prefix = _discover_ui_artifact_prefixes(live_config)
  ui_plan = detect.evaluate_changes(live_config, "pull_request", (f"{ui_server_prefix}main.ts",))
  ui_jobs = {item.job.id for item in ui_plan.decisions if item.run}
  assert {
    "check-bundle",
    "check-deep-browser",
    "check-tests-ui",
    "check-lint-ts",
    "check-lint-ts-ast",
  } <= ui_jobs
  assert {
    "check-tarski",
    "check-lint-rust",
    "check-lint-wasm",
    "check-doc-rust",
    "check-lint-rust-ast",
    "check-lint-css",
    "check-lint-html",
    "check-tests-rust",
    "check-miri",
    "check-deep-native",
    "check-deep-wasm",
  }.isdisjoint(ui_jobs)
  ui_lanes = {lane.leg.yaml_id for lane in ui_plan.lane_decisions if lane.run}
  assert ui_lanes == {
    "tarski",
    "node",
    "bundle",
    "bundle-windows",
    "bundle-macos",
    "deep-browser",
  }

  if dep_prefix:
    dep_plan = detect.evaluate_changes(live_config, "pull_request", (f"{dep_prefix}assert.ts",))
    dep_jobs = {item.job.id for item in dep_plan.decisions if item.run}
    assert {"check-bundle", "check-tests-ui"} <= dep_jobs
    assert "check-tests-rust" not in dep_jobs

  smoke_target = live_config.targets["ui-smoke"]
  smoke_pattern = smoke_target.paths[0]
  smoke_file = (
    f"{smoke_pattern.split('*', 1)[0]}static_assets_test.ts"
    if "*" in smoke_pattern
    else smoke_pattern
  )
  assert smoke_target.stratum == "s2"
  smoke_plan = detect.evaluate_changes(live_config, "pull_request", (smoke_file,))
  smoke_jobs = {item.job.id for item in smoke_plan.decisions if item.run}
  assert "check-bundle" in smoke_jobs
  assert "check-deep-browser" not in smoke_jobs
  assert "check-tests-ui" not in smoke_jobs
  assert "check-tests-rust" not in smoke_jobs

  unowned_plan = detect.evaluate_changes(live_config, "pull_request", ("SECURITY.md",))
  assert unowned_plan.unconditional_reason is not None
  assert "Unowned paths" in unowned_plan.unconditional_reason
  assert all(item.run and item.matched_files == ("SECURITY.md",) for item in unowned_plan.decisions)

  filtered_job = schema.JobSpec(
    id="check-downstream-ts",
    emoji="🟦",
    toolchains=(),
    paths=(),
    step_name="Check TS",
    run=("echo ok",),
    targets=("downstream",),
    filter_globs=("**/*.ts",),
  )
  synthetic_config = dataclasses.replace(
    live_config,
    targets={
      "upstream": targets.TargetNode(id="upstream", stratum="s1", paths=("packages/up/**",)),
      "downstream": targets.TargetNode(
        id="downstream",
        stratum="s1",
        paths=("packages/down/**",),
        deps=("upstream",),
      ),
    },
    jobs=(filtered_job,),
    lanes=(
      schema.LaneSpec(
        id="lane-ts",
        emoji="🟦",
        runners=("ubuntu",),
        checks=("check-downstream-ts",),
      ),
    ),
  )
  up_ts_plan = detect.evaluate_changes(synthetic_config, "pull_request", ("packages/up/index.ts",))
  assert up_ts_plan.decisions[0].run is True
  assert up_ts_plan.decisions[0].matched_files == ("packages/up/index.ts",)
  assert up_ts_plan.lane_decisions[0].run is True
  up_css_plan = detect.evaluate_changes(
    synthetic_config, "pull_request", ("packages/up/style.css",)
  )
  assert up_css_plan.decisions[0].run is False
  assert up_css_plan.lane_decisions[0].run is False


@pytest.mark.live_repo
def test_e2e_browser_target_routing_isolates_tier1_bundle() -> None:
  live_config = config.load_config()
  e2e_target = live_config.targets["ui-e2e"]
  e2e_pattern = e2e_target.paths[0]
  e2e_file = (
    f"{e2e_pattern.split('*', 1)[0]}host_boot_test.ts" if "*" in e2e_pattern else e2e_pattern
  )
  assert e2e_target.stratum == "s2"
  e2e_plan = detect.evaluate_changes(live_config, "pull_request", (e2e_file,))
  e2e_jobs = {item.job.id for item in e2e_plan.decisions if item.run}
  assert "check-deep-browser" in e2e_jobs
  assert {"check-bundle", "check-tests-ui", "check-tests-rust", "check-deep-wasm"}.isdisjoint(
    e2e_jobs
  )
  e2e_lanes = {lane.leg.yaml_id for lane in e2e_plan.lane_decisions if lane.run}
  assert e2e_lanes == {"tarski", "node", "deep-browser"}


@pytest.mark.live_repo
def test_detect_cli_outputs_and_exit_codes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
  error = io.StringIO()
  assert detect.run_cli(["--unexpected"], error_stream=error) == 2
  assert "Usage:" in error.getvalue()

  out_file = tmp_path / "output.txt"
  sum_file = tmp_path / "summary.md"
  monkeypatch.setenv("GITHUB_EVENT_NAME", "workflow_dispatch")
  monkeypatch.setenv("GITHUB_OUTPUT", str(out_file))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(sum_file))
  stdout = io.StringIO()
  assert detect.run_cli([], out_stream=stdout) == 0
  dispatch_outputs = out_file.read_text(encoding="utf-8")
  assert "check-spelling=true\n" in dispatch_outputs
  assert "lane-s0-tarski=true\n" in dispatch_outputs
  assert "lane-s0-tarski-windows=true\n" in dispatch_outputs
  assert "lane-s0-tarski-macos=true\n" in dispatch_outputs
  assert "lane-tarski=true\n" in dispatch_outputs
  assert "lane-mutants=false\n" in dispatch_outputs
  assert "## 🔮 CI Change Detection" in sum_file.read_text(encoding="utf-8")

  docs_out_file = tmp_path / "docs_github_output.txt"
  monkeypatch.setenv("GITHUB_OUTPUT", str(docs_out_file))
  monkeypatch.setenv("GITHUB_EVENT_NAME", "pull_request")
  monkeypatch.setenv("GITHUB_BASE_REF", "main")
  monkeypatch.setattr(detect, "collect_pr_changed_files", _fake_docs_changed_files)
  assert detect.run_cli([], out_stream=io.StringIO()) == 0
  docs_outputs = docs_out_file.read_text(encoding="utf-8")
  assert "check-tarski=false\n" in docs_outputs
  assert "lane-s0-tarski=false\n" in docs_outputs
  assert "lane-s0-tarski-windows=false\n" in docs_outputs
  assert "lane-s0-tarski-macos=false\n" in docs_outputs
  assert "lane-tarski=true\n" in docs_outputs
  assert "lane-node=true\n" in docs_outputs
  assert "lane-python=true\n" in docs_outputs
  assert "lane-pytest=false\n" in docs_outputs
  assert "lane-pytest-windows=false\n" in docs_outputs

  monkeypatch.undo()
  monkeypatch.setenv("GITHUB_OUTPUT", str(out_file))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(sum_file))
  monkeypatch.setenv("GITHUB_EVENT_NAME", "pull_request")
  monkeypatch.setenv("GITHUB_BASE_REF", "--bad-ref")
  fail_error = io.StringIO()
  assert detect.run_cli([], error_stream=fail_error) == 1
  assert "Invalid GITHUB_BASE_REF" in fail_error.getvalue()


@pytest.mark.live_repo
def test_mutants_jobs_isolate_s0_and_s1_rust_triggers() -> None:
  live_config = config.load_config()

  s0_rs_plan = detect.evaluate_changes(
    live_config, "pull_request", ("tools/tarski/crates/tarski_core/src/lib.rs",)
  )
  s0_rs_jobs = {item.job.id for item in s0_rs_plan.decisions if item.run}
  assert {"check-tarski", "check-mutants-tarski"} <= s0_rs_jobs
  assert "check-mutants" not in s0_rs_jobs
  s0_rs_lanes = {lane.leg.yaml_id for lane in s0_rs_plan.lane_decisions if lane.run}
  assert {
    "s0-tarski",
    "s0-tarski-windows",
    "s0-tarski-macos",
    "tarski",
    "s0-mutants",
  } <= s0_rs_lanes
  assert "mutants" not in s0_rs_lanes

  s0_mutants_config_jobs = {
    item.job.id
    for item in detect.evaluate_changes(
      live_config, "pull_request", ("tools/tarski/.cargo/mutants.toml",)
    ).decisions
    if item.run
  }
  assert "check-mutants-tarski" in s0_mutants_config_jobs
  assert "check-mutants" not in s0_mutants_config_jobs

  s0_cargo_config_jobs = {
    item.job.id
    for item in detect.evaluate_changes(
      live_config, "pull_request", ("tools/tarski/.cargo/config.toml",)
    ).decisions
    if item.run
  }
  assert {"check-tarski", "check-mutants-tarski"} <= s0_cargo_config_jobs
  assert "check-mutants" not in s0_cargo_config_jobs

  runner_jobs = {
    item.job.id
    for item in detect.evaluate_changes(
      live_config, "pull_request", ("tools/tasks/mutants.py",)
    ).decisions
    if item.run
  }
  assert {"check-mutants", "check-mutants-tarski"} <= runner_jobs


@pytest.mark.live_repo
def test_css_html_docs_and_tarski_lane_routing() -> None:
  live_config = config.load_config()
  ui_server_prefix, _ = _discover_ui_artifact_prefixes(live_config)

  css_plan = detect.evaluate_changes(
    live_config, "pull_request", (f"{ui_server_prefix}styles.css",)
  )
  css_jobs = {item.job.id for item in css_plan.decisions if item.run}
  assert {"check-architecture", "check-lint-css"} <= css_jobs
  assert {"check-tarski", "check-lint-html", "check-lint-rust-ast"}.isdisjoint(css_jobs)
  css_lanes = {lane.leg.yaml_id for lane in css_plan.lane_decisions if lane.run}
  assert "tarski" in css_lanes
  assert {"s0-tarski", "s0-tarski-windows", "s0-tarski-macos"}.isdisjoint(css_lanes)

  html_plan = detect.evaluate_changes(
    live_config, "pull_request", (f"{ui_server_prefix}index.html",)
  )
  html_jobs = {item.job.id for item in html_plan.decisions if item.run}
  assert {"check-architecture", "check-lint-html"} <= html_jobs
  assert {"check-tarski", "check-lint-css", "check-lint-rust-ast"}.isdisjoint(html_jobs)

  docs_plan = detect.evaluate_changes(live_config, "pull_request", ("docs/plans/backlog.md",))
  docs_jobs = {item.job.id for item in docs_plan.decisions if item.run}
  assert {"check-spelling", "check-format-oxfmt", "check-lint-markdown", "check-architecture"} <= (
    docs_jobs
  )
  assert {"check-tarski", "check-tests-python"}.isdisjoint(docs_jobs)
  docs_lanes = {lane.leg.yaml_id for lane in docs_plan.lane_decisions if lane.run}
  assert docs_lanes == {"tarski", "node", "python"}

  _, foundation_lib = _discover_host_and_foundation_rust_sources()
  foundation_manifest = (Path(foundation_lib).parent.parent / "Cargo.toml").as_posix()
  manifest_plan = detect.evaluate_changes(live_config, "pull_request", (foundation_manifest,))
  manifest_jobs = {item.job.id for item in manifest_plan.decisions if item.run}
  assert "check-lint-rust-ast" in manifest_jobs


@pytest.mark.live_repo
def test_agent_docs_split_and_tarski_producer_only_on_tarski_changes() -> None:
  live_config = config.load_config()
  _, foundation_lib = _discover_host_and_foundation_rust_sources()

  for primary_only_path in (
    "docs/plans/backlog.md",
    ".agents/skills/s0-verifiers-and-lsp/SKILL.md",
  ):
    plan = detect.evaluate_changes(live_config, "pull_request", (primary_only_path,))
    jobs = {item.job.id for item in plan.decisions if item.run}
    assert "check-tests-python" not in jobs
    assert "check-tarski" not in jobs

  for non_tarski_consumer_path, expected_consumer in (
    (foundation_lib, "check-deep-native"),
    ("tools/tasks/clean.py", "check-tests-python"),
    (".agents/review_overlay.md", "check-tests-python"),
    (".agents/skills/review-loop/references/checklist.md", "check-tests-python"),
    (".agents/skills/git-workflow/scripts/git_guard.py", "check-tests-python"),
  ):
    plan = detect.evaluate_changes(live_config, "pull_request", (non_tarski_consumer_path,))
    jobs = {item.job.id for item in plan.decisions if item.run}
    assert expected_consumer in jobs
    assert "check-tarski" not in jobs
    lanes = {lane.leg.yaml_id for lane in plan.lane_decisions if lane.run}
    assert {"s0-tarski", "s0-tarski-windows", "s0-tarski-macos"}.isdisjoint(lanes)

  tarski_plan = detect.evaluate_changes(
    live_config, "pull_request", ("tools/tarski/crates/tarski/src/main.rs",)
  )
  tarski_jobs = {item.job.id for item in tarski_plan.decisions if item.run}
  assert {"check-tarski", "check-deep-native", "check-tests-python"} <= tarski_jobs
  tarski_lanes = {lane.leg.yaml_id for lane in tarski_plan.lane_decisions if lane.run}
  assert {"s0-tarski", "s0-tarski-windows", "s0-tarski-macos", "tarski"} <= tarski_lanes


@pytest.mark.live_repo
def test_resolve_job_inputs_map_and_match_files() -> None:
  live_config = config.load_config()
  _, foundation_lib = _discover_host_and_foundation_rust_sources()
  sample_files = (
    "docs/plans/backlog.md",
    foundation_lib,
    "mise.toml",
    "project.toml",
    "stray_unowned.txt",
    "tarski.toml",
    "tools/tarski/crates/tarski/src/main.rs",
  )
  assert detect.match_files(("**/*.md", "mise.toml"), sample_files) == (
    "docs/plans/backlog.md",
    "mise.toml",
  )

  with_tools = detect.resolve_job_inputs_map(live_config, sample_files, include_tool_deps=True)
  without_tools = detect.resolve_job_inputs_map(live_config, sample_files, include_tool_deps=False)
  assert "tools/tarski/crates/tarski/src/main.rs" in with_tools["check-lint-ts-ast"]
  assert "tools/tarski/crates/tarski/src/main.rs" not in without_tools["check-lint-ts-ast"]
  assert "tools/tarski/crates/tarski/src/main.rs" not in with_tools["check-lint-ts"]
  assert "tools/tarski/crates/tarski/src/main.rs" in with_tools["check-deep-native"]
  assert "tools/tarski/crates/tarski/src/main.rs" not in with_tools["check-miri"]
  assert {"mise.toml", "project.toml", "stray_unowned.txt", "tarski.toml"} <= set(
    with_tools["check-lint-ts-ast"]
  )
  assert {"mise.toml", "stray_unowned.txt"} <= set(with_tools["check-lint-markdown"])


@pytest.mark.live_repo
@settings(max_examples=30)
@given(
  stems=st.lists(
    st.text(min_size=1, max_size=16, alphabet="abcdefghijklmnopqrstuvwxyz0123456789_"),
    min_size=1,
    max_size=6,
  )
)
def test_pr_change_detection_schedules_exact_rust_pipeline_for_foundation_files(
  stems: list[str],
) -> None:
  live_config = config.load_config()
  _, foundation_lib = _discover_host_and_foundation_rust_sources()
  foundation_source = Path(foundation_lib).parent.as_posix()
  changed = tuple(f"{foundation_source}/{stem}.rs" for stem in stems)
  plan = detect.evaluate_changes(live_config, "pull_request", changed)
  scheduled = {item.job.id for item in plan.decisions if item.run}
  assert scheduled == EXPECTED_FOUNDATION_RUST_JOBS


@settings(max_examples=30)
@given(
  patterns=st.lists(
    st.sampled_from(
      [
        "Cargo.toml",
        "docs/plans/backlog.md",
        "crates/**",
        "tools/tasks/**",
        "**/*.rs",
        "**/*.ts",
        "**/.gitignore",
        "**/Cargo.toml",
        "crates/*/Cargo.toml",
        ".*",
      ]
    ),
    min_size=0,
    max_size=6,
  ),
  paths=st.lists(
    st.sampled_from(
      [
        ".gitignore",
        ".ruff.toml",
        "Cargo.toml",
        "crates/alpha/Cargo.toml",
        "crates/alpha/src/lib.rs",
        "docs/plans/backlog.md",
        "tools/tasks/.gitignore",
        "tools/tasks/clean.py",
        "web/src/.ts",
        "web/src/app.ts",
      ]
    ),
    min_size=0,
    max_size=8,
  ),
)
def test_match_files_fast_path_equals_pure_posix_full_match(
  patterns: list[str],
  paths: list[str],
) -> None:
  expected = tuple(
    p for p in paths if any(PurePosixPath(p).full_match(pattern) for pattern in patterns)
  )
  assert detect.match_files(patterns, paths) == expected
