"""Live-repository workspace crate, tsconfig, hook, and Target-DAG coverage tests."""

import os
import shlex
import subprocess
from pathlib import Path, PurePosixPath
from typing import cast

import pytest

from tools.ci import config, decoders, detect, git_cli


IGNORED_SCAN_DIRS = frozenset(
  {".cache", ".git", ".hypothesis", ".pytest_cache", ".venv", "node_modules", "target"}
)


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

  s0_plan = detect.evaluate_changes(live_config, "pull_request", ("tools/tarski/Cargo.toml",))
  s0_jobs = {item.job.id for item in s0_plan.decisions if item.run}
  assert {
    "check-deep-native",
    "check-deep-wasm",
    "check-deny",
    "check-format-rust",
    "check-lint-python-ast",
    "check-lint-ts-ast",
    "check-tarski",
    "check-tests-python",
    "check-tests-vsix",
    "check-thresholds",
  } <= s0_jobs
  assert {
    "check-lint-python",
    "check-lint-ts",
    "check-miri",
    "check-mutants",
    "check-mutants-tarski",
    "check-lint-rust",
    "check-lint-wasm",
    "check-doc-rust",
    "check-tests-rust",
    "check-bundle",
  }.isdisjoint(s0_jobs)
  assert {"s0-tarski", "s0-tarski-windows", "s0-tarski-macos", "tarski"} <= {
    lane.leg.yaml_id for lane in s0_plan.lane_decisions if lane.run
  }

  check_bundle_job = next(job for job in live_config.jobs if job.id == "check-bundle")
  check_bundle_inputs = set(
    detect.resolve_job_inputs_map(
      live_config,
      tuple(
        f"{member}/src/lib.rs"
        if (config.REPO_ROOT / member / "src" / "lib.rs").is_file()
        else f"{member}/src/main.rs"
        for member in members
      ),
    )["check-bundle"]
  )
  assert check_bundle_job.targets
  assert check_bundle_inputs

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
      "check-lint-wasm",
      "check-doc-rust",
      "check-tests-python",
      "check-tests-rust",
      "check-miri",
      "check-deep-native",
      "check-deep-wasm",
      "check-deny",
      "check-bundle",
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
      "check-doc-rust",
      "check-tests-rust",
    }
    if source_path in check_bundle_inputs:
      expected_source_jobs.add("check-bundle")
    assert expected_source_jobs <= source_jobs
    assert source_jobs & {"check-miri", "check-deep-native", "check-deep-wasm"}
    if source_path not in check_bundle_inputs:
      assert "check-bundle" not in source_jobs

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
    assert {"check-types-ts", "check-lint-ts", "check-lint-ts-ast", "check-tests-python"} <= ts_jobs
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
