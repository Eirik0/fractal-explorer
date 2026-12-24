"""Unit tests for tools.ci.detect, Target-DAG reverse dependencies, and PR change routing."""

import dataclasses
import io
import os
import shlex
import subprocess
from pathlib import Path, PurePosixPath
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci import config, decoders, detect, git_cli, targets


IGNORED_SCAN_DIRS = frozenset(
  {".cache", ".git", ".hypothesis", ".pytest_cache", ".venv", "node_modules", "target"}
)
EXPECTED_FOUNDATION_RUST_JOBS = frozenset(
  {
    "check-spelling",
    "check-format-rust",
    "check-tarski",
    "check-architecture",
    "check-thresholds",
    "check-lint-rust",
    "check-lint-rust-ast",
    "check-tests-rust",
    "check-miri",
    "check-deep-native",
    "check-deep-wasm",
    "check-mutants",
    "build-release",
  }
)
EXPECTED_HOST_RUST_JOBS = EXPECTED_FOUNDATION_RUST_JOBS - {"check-miri", "check-deep-wasm"}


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


def _discover_ui_artifact_prefixes(live_config: config.CiConfig) -> tuple[str, str]:
  ui_artifact_id = next(
    dep for target in live_config.targets.values() for dep in target.artifact_deps
  )
  ui_target = live_config.targets[ui_artifact_id]
  ui_server_prefix = next(pattern.split("*", 1)[0] for pattern in ui_target.paths if "*" in pattern)
  dep_prefix = (
    live_config.targets[ui_target.deps[0]].paths[0].split("*", 1)[0] if ui_target.deps else ""
  )
  return ui_server_prefix, dep_prefix


@pytest.mark.live_repo
def test_change_detection_modes_target_dag_propagation_and_git_diff(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  live_config = config.load_config()
  dispatch_plan = detect.evaluate_changes(live_config, "workflow_dispatch", ())
  assert all(item.run == (not item.job.pr_only) for item in dispatch_plan.decisions)
  assert not next(item for item in dispatch_plan.decisions if item.job.id == "check-mutants").run
  assert not next(
    item for item in dispatch_plan.decisions if item.job.id == "check-mutants-tarski"
  ).run

  infra_plan = detect.evaluate_changes(live_config, "pull_request", (".github/ci.toml",))
  assert all(item.run for item in infra_plan.decisions)

  host_main, foundation_lib = _discover_host_and_foundation_rust_sources()
  for rust_path, expected_jobs in (
    (host_main, EXPECTED_HOST_RUST_JOBS),
    (foundation_lib, EXPECTED_FOUNDATION_RUST_JOBS),
  ):
    rust_plan = detect.evaluate_changes(live_config, "pull_request", (rust_path,))
    scheduled = {item.job.id for item in rust_plan.decisions if item.run}
    assert scheduled == expected_jobs
    assert "check-tests-vsix" not in scheduled
    assert all(not item.matrix_run for item in rust_plan.decisions if not item.job.os_matrix)
    summary = detect.render_detection_summary(rust_plan)
    assert f"**{len(expected_jobs)} / {len(live_config.jobs)}**" in summary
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
    "check-tarski",
    "check-tests-vsix",
    "check-thresholds",
    "check-types-ts",
  } <= vsix_jobs
  assert "check-tests-ui" not in vsix_jobs
  assert "check-tests-rust" not in vsix_jobs
  assert "build-release" not in vsix_jobs

  py_task_plan = detect.evaluate_changes(
    live_config,
    "pull_request",
    ("tools/tasks/clean.py",),
  )
  py_task_jobs = {item.job.id for item in py_task_plan.decisions if item.run}
  assert {
    "check-lint-python",
    "check-types-python",
    "check-tests-python",
  } <= py_task_jobs
  assert "check-lint-ts" not in py_task_jobs
  assert "build-release" not in py_task_jobs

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
  assert {"build-release", "check-tests-ui"} <= ui_jobs
  ui_tarski = next(item for item in ui_plan.decisions if item.job.id == "check-tarski")
  assert ui_tarski.run and not ui_tarski.matrix_run
  assert {
    "check-lint-rust",
    "check-lint-rust-ast",
    "check-lint-css",
    "check-lint-html",
    "check-tests-rust",
    "check-miri",
    "check-deep-native",
    "check-deep-wasm",
  }.isdisjoint(ui_jobs)

  if dep_prefix:
    dep_plan = detect.evaluate_changes(live_config, "pull_request", (f"{dep_prefix}assert.ts",))
    dep_jobs = {item.job.id for item in dep_plan.decisions if item.run}
    assert {"build-release", "check-tests-ui"} <= dep_jobs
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
  assert "build-release" in smoke_jobs
  assert "check-tests-ui" not in smoke_jobs
  assert "check-tests-rust" not in smoke_jobs

  unowned_plan = detect.evaluate_changes(live_config, "pull_request", ("SECURITY.md",))
  assert unowned_plan.unconditional_reason is not None
  assert "Unowned paths" in unowned_plan.unconditional_reason
  assert all(item.run and item.matched_files == ("SECURITY.md",) for item in unowned_plan.decisions)

  filtered_job = config.JobSpec(
    id="check-downstream-ts",
    emoji="🟦",
    toolchains=(),
    needs=(),
    os_matrix=False,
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
  )
  up_ts_plan = detect.evaluate_changes(synthetic_config, "pull_request", ("packages/up/index.ts",))
  assert up_ts_plan.decisions[0].run is True
  assert up_ts_plan.decisions[0].matched_files == ("packages/up/index.ts",)
  up_css_plan = detect.evaluate_changes(
    synthetic_config, "pull_request", ("packages/up/style.css",)
  )
  assert up_css_plan.decisions[0].run is False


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
  assert "check-tarski-windows=true\n" in dispatch_outputs
  assert "check-tarski-macos=true\n" in dispatch_outputs
  assert "## 🔮 CI Change Detection" in sum_file.read_text(encoding="utf-8")

  primary_out_file = tmp_path / "primary_github_output.txt"
  monkeypatch.setenv("GITHUB_OUTPUT", str(primary_out_file))
  monkeypatch.setenv("GITHUB_EVENT_NAME", "pull_request")
  monkeypatch.setenv("GITHUB_BASE_REF", "main")
  monkeypatch.setattr(detect, "collect_pr_changed_files", _fake_docs_changed_files)
  assert detect.run_cli([], out_stream=io.StringIO()) == 0
  primary_outputs = primary_out_file.read_text(encoding="utf-8")
  assert "check-tarski=true\n" in primary_outputs
  assert "check-tarski-windows=false\n" in primary_outputs
  assert "check-tarski-macos=false\n" in primary_outputs
  assert "check-tests-python=false\n" in primary_outputs

  monkeypatch.undo()
  monkeypatch.setenv("GITHUB_OUTPUT", str(out_file))
  monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(sum_file))
  monkeypatch.setenv("GITHUB_EVENT_NAME", "pull_request")
  monkeypatch.setenv("GITHUB_BASE_REF", "--bad-ref")
  fail_error = io.StringIO()
  assert detect.run_cli([], error_stream=fail_error) == 1
  assert "Invalid GITHUB_BASE_REF" in fail_error.getvalue()


def _fake_docs_changed_files(_root: Path, _base: str) -> tuple[str, ...]:
  return ("docs/plans/backlog.md",)


def _discover_repo_tsconfigs(repo_root: Path) -> list[str]:
  found: list[str] = []
  for current_root, dirnames, filenames in os.walk(repo_root):
    dirnames[:] = sorted(name for name in dirnames if name not in IGNORED_SCAN_DIRS)
    found.extend(
      (Path(current_root) / filename).relative_to(repo_root).as_posix()
      for filename in sorted(filenames)
      if filename.startswith("tsconfig") and filename.endswith(".json")
    )
  return sorted(found)


def _expand_tsconfig_references(repo_root: Path, seeds: list[str]) -> set[str]:
  visited: set[str] = set()
  stack = list(seeds)
  while stack:
    relative_path = stack.pop()
    if relative_path in visited:
      continue
    visited.add(relative_path)
    config_path = repo_root / relative_path
    data = decoders.load_jsonc_object(config_path.read_text(encoding="utf-8"))
    for ref in cast("list[dict[str, str]]", data.get("references", [])):
      target = (config_path.parent / ref["path"]).resolve()
      if target.is_dir():
        target /= "tsconfig.json"
      stack.append(target.relative_to(repo_root).as_posix())
  return visited


def _collect_hook_python_scripts(node: object) -> list[str]:
  if isinstance(node, dict):
    mapping = cast("dict[str, object]", node)
    command = mapping.get("command")
    scripts = (
      [token for token in shlex.split(command) if token.endswith(".py")]
      if isinstance(command, str)
      else []
    )
    for value in mapping.values():
      scripts.extend(_collect_hook_python_scripts(value))
    return scripts
  if isinstance(node, list):
    out: list[str] = []
    for item in cast("list[object]", node):
      out.extend(_collect_hook_python_scripts(item))
    return out
  return []


@pytest.mark.live_repo
def test_ci_and_justfile_cover_all_workspace_crates_tsconfigs_tests_and_hooks() -> None:
  live_config = config.load_config()
  cargo_raw = decoders.load_toml_object(
    (config.REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
  )
  workspace_table = cast("dict[str, object]", cargo_raw["workspace"])
  assert workspace_table.get("exclude") == ["tools/tarski"]
  members = cast("list[str]", workspace_table["members"])
  assert members

  s0_jobs = {
    item.job.id
    for item in detect.evaluate_changes(
      live_config, "pull_request", ("tools/tarski/Cargo.toml",)
    ).decisions
    if item.run
  }
  assert {
    "check-deep-native",
    "check-deep-wasm",
    "check-deny",
    "check-format-rust",
    "check-lint-python",
    "check-tarski",
    "check-tests-python",
    "check-tests-vsix",
    "check-thresholds",
  } <= s0_jobs
  assert {
    "check-miri",
    "check-mutants",
    "check-mutants-tarski",
    "check-lint-rust",
    "check-tests-rust",
    "build-release",
  }.isdisjoint(s0_jobs)

  build_release_job = next(job for job in live_config.jobs if job.id == "build-release")
  build_release_inputs = set(
    detect.resolve_job_inputs_map(
      live_config,
      tuple(
        f"{member}/src/lib.rs"
        if (config.REPO_ROOT / member / "src" / "lib.rs").is_file()
        else f"{member}/src/main.rs"
        for member in members
      ),
    )["build-release"]
  )
  assert build_release_job.targets
  assert build_release_inputs

  for member in members:
    manifest_jobs = {
      item.job.id
      for item in detect.evaluate_changes(
        live_config, "pull_request", (f"{member}/Cargo.toml",)
      ).decisions
      if item.run
    }
    assert {
      "check-format-rust",
      "check-lint-rust",
      "check-tests-python",
      "check-tests-rust",
      "check-miri",
      "check-deep-native",
      "check-deep-wasm",
      "check-deny",
      "build-release",
    } <= manifest_jobs

    source_path = (
      f"{member}/src/lib.rs"
      if (config.REPO_ROOT / member / "src" / "lib.rs").is_file()
      else f"{member}/src/main.rs"
    )
    source_jobs = {
      item.job.id
      for item in detect.evaluate_changes(live_config, "pull_request", (source_path,)).decisions
      if item.run
    }
    expected_source_jobs = {
      "check-format-rust",
      "check-lint-rust",
      "check-tests-rust",
    }
    if source_path in build_release_inputs:
      expected_source_jobs.add("build-release")
    assert expected_source_jobs <= source_jobs
    assert source_jobs & {"check-miri", "check-deep-native", "check-deep-wasm"}
    if source_path not in build_release_inputs:
      assert "build-release" not in source_jobs

  raw_just = subprocess.check_output(
    ["just", "--justfile", str(config.REPO_ROOT / "justfile"), "--dump", "--dump-format", "json"],
    text=True,
    encoding="utf-8",
  )
  just_recipes = cast(
    "dict[str, dict[str, object]]", decoders.load_json_object(raw_just)["recipes"]
  )
  ts_body = cast("list[list[object]]", just_recipes["check-types-ts"]["body"])[0]
  tsc_seeds = [
    token for token in shlex.split("".join(str(p) for p in ts_body)) if token.endswith(".json")
  ]
  covered_tsconfigs = _expand_tsconfig_references(config.REPO_ROOT, tsc_seeds)
  for relative_config in _discover_repo_tsconfigs(config.REPO_ROOT):
    ts_jobs = {
      item.job.id
      for item in detect.evaluate_changes(live_config, "pull_request", (relative_config,)).decisions
      if item.run
    }
    assert {"check-types-ts", "check-lint-ts", "check-tests-python"} <= ts_jobs
    if relative_config != "tsconfig.base.json":
      assert relative_config in covered_tsconfigs

  pyproject = decoders.load_toml_object(
    (config.REPO_ROOT / "pyproject.toml").read_text(encoding="utf-8")
  )
  pytest_options = cast(
    "dict[str, object]", cast("dict[str, object]", pyproject["tool"])["pytest"]
  )["ini_options"]
  testpaths = [
    Path(entry)
    for entry in cast("list[str]", cast("dict[str, object]", pytest_options)["testpaths"])
  ]
  for scan_dir in ("tools", ".agents"):
    assert not list((config.REPO_ROOT / scan_dir).rglob("test_*.py"))
    for test_file in sorted((config.REPO_ROOT / scan_dir).rglob("*_test.py")):
      relative_test = test_file.relative_to(config.REPO_ROOT)
      assert any(relative_test.is_relative_to(root) for root in testpaths)

  hooks_path = config.REPO_ROOT / ".agents" / "hooks.json"
  py_scripts = _collect_hook_python_scripts(
    decoders.load_json_object(hooks_path.read_text(encoding="utf-8"))
  )
  assert py_scripts
  for relative_script in py_scripts:
    assert (hooks_path.parent / relative_script).is_file()


@pytest.mark.live_repo
def test_mutants_jobs_isolate_s0_and_s1_rust_triggers() -> None:
  live_config = config.load_config()

  s0_rs_jobs = {
    item.job.id
    for item in detect.evaluate_changes(
      live_config, "pull_request", ("tools/tarski/crates/tarski_core/src/lib.rs",)
    ).decisions
    if item.run
  }
  assert {"check-tarski", "check-mutants-tarski"} <= s0_rs_jobs
  assert "check-mutants" not in s0_rs_jobs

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
def test_hooks_json_and_ruff_toml_enforce_uniform_py315_target() -> None:
  live_config = config.load_config()
  for trigger_file in (".agents/hooks.json", ".ruff.toml"):
    scheduled = {
      item.job.id
      for item in detect.evaluate_changes(live_config, "pull_request", (trigger_file,)).decisions
      if item.run
    }
    assert "check-tests-python" in scheduled

  ruff_config = decoders.load_toml_object(
    (config.REPO_ROOT / ".ruff.toml").read_text(encoding="utf-8")
  )
  assert ruff_config.get("target-version") == "py315"
  assert "per-file-target-version" not in ruff_config


@pytest.mark.live_repo
def test_targets_cover_every_tracked_file_and_ci_paths_avoid_shadowing_wildcards() -> None:
  live_config = config.load_config()
  raw_tracked = git_cli.run_git(config.REPO_ROOT, "ls-files", "-z").stdout
  tracked_files = [entry for entry in raw_tracked.split("\0") if entry]
  assert tracked_files
  unowned = [
    relative_path
    for relative_path in tracked_files
    if not any(
      any(PurePosixPath(relative_path).full_match(pattern) for pattern in node.paths)
      and not any(PurePosixPath(relative_path).full_match(ex) for ex in node.exclude_paths)
      for node in live_config.targets.values()
    )
  ]
  assert unowned == [], f"Tracked files missing from project.toml [[targets]]: {unowned}"

  for job in live_config.jobs:
    shadow_globs = [pattern for pattern in job.paths if pattern.startswith("**/")]
    assert shadow_globs == [], (
      f"Job '{job.id}' uses global wildcard paths {shadow_globs} instead of targets + filter_globs"
    )


@pytest.mark.live_repo
def test_css_and_html_domain_job_routing() -> None:
  live_config = config.load_config()
  ui_server_prefix, _ = _discover_ui_artifact_prefixes(live_config)

  css_plan = detect.evaluate_changes(
    live_config, "pull_request", (f"{ui_server_prefix}styles.css",)
  )
  css_jobs = {item.job.id for item in css_plan.decisions if item.run}
  assert {"check-tarski", "check-architecture", "check-lint-css"} <= css_jobs
  assert "check-lint-html" not in css_jobs
  assert "check-lint-rust-ast" not in css_jobs
  css_tarski = next(item for item in css_plan.decisions if item.job.id == "check-tarski")
  assert css_tarski.run
  assert not css_tarski.matrix_run

  html_plan = detect.evaluate_changes(
    live_config, "pull_request", (f"{ui_server_prefix}index.html",)
  )
  html_jobs = {item.job.id for item in html_plan.decisions if item.run}
  assert {"check-tarski", "check-architecture", "check-lint-html"} <= html_jobs
  assert "check-lint-css" not in html_jobs
  assert "check-lint-rust-ast" not in html_jobs

  docs_plan = detect.evaluate_changes(live_config, "pull_request", ("docs/plans/backlog.md",))
  docs_jobs = {item.job.id for item in docs_plan.decisions if item.run}
  assert {
    "check-spelling",
    "check-format-oxfmt",
    "check-lint-markdown",
    "check-tarski",
  } <= docs_jobs
  assert "check-tests-python" not in docs_jobs
  assert "▶️ Run (primary OS)" in detect.render_detection_summary(docs_plan)

  _, foundation_lib = _discover_host_and_foundation_rust_sources()
  foundation_manifest = (Path(foundation_lib).parent.parent / "Cargo.toml").as_posix()
  manifest_plan = detect.evaluate_changes(live_config, "pull_request", (foundation_manifest,))
  manifest_jobs = {item.job.id for item in manifest_plan.decisions if item.run}
  assert "check-lint-rust-ast" in manifest_jobs


@pytest.mark.live_repo
def test_producer_matrix_closure_and_agent_docs_split() -> None:
  live_config = config.load_config()
  _, foundation_lib = _discover_host_and_foundation_rust_sources()

  for primary_only_path in (
    "docs/plans/backlog.md",
    ".agents/skills/s0-verifiers-and-lsp/SKILL.md",
  ):
    plan = detect.evaluate_changes(live_config, "pull_request", (primary_only_path,))
    jobs = {item.job.id for item in plan.decisions if item.run}
    assert "check-tests-python" not in jobs
    tarski = next(item for item in plan.decisions if item.job.id == "check-tarski")
    assert tarski.run
    assert not tarski.matrix_run

  for matrix_path, expected_consumer in (
    ("tools/tarski/crates/tarski/src/main.rs", "check-tarski"),
    (foundation_lib, "check-deep-native"),
    ("tools/tasks/clean.py", "check-tests-python"),
    (".agents/review_overlay.md", "check-tests-python"),
    (".agents/skills/review-loop/references/checklist.md", "check-tests-python"),
    (".agents/skills/git-workflow/scripts/git_guard.py", "check-tests-python"),
  ):
    plan = detect.evaluate_changes(live_config, "pull_request", (matrix_path,))
    jobs = {item.job.id for item in plan.decisions if item.run}
    assert expected_consumer in jobs
    tarski = next(item for item in plan.decisions if item.job.id == "check-tarski")
    assert tarski.run
    assert tarski.matrix_run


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
  assert "tools/tarski/crates/tarski/src/main.rs" in with_tools["check-lint-ts"]
  assert "tools/tarski/crates/tarski/src/main.rs" not in without_tools["check-lint-ts"]
  assert "tools/tarski/crates/tarski/src/main.rs" in with_tools["check-deep-native"]
  assert "tools/tarski/crates/tarski/src/main.rs" not in with_tools["check-miri"]
  assert {"mise.toml", "project.toml", "stray_unowned.txt", "tarski.toml"} <= set(
    with_tools["check-lint-ts"]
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
