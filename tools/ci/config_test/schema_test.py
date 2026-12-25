"""Unit tests for `.github/ci.toml` schema, `[[lanes]]`, handoff, and linter trigger validation."""

import os
import subprocess
import sys
from pathlib import Path

import pytest

from tools.ci import config, detect, schema


MINIMAL_TOML_HEADER = """
name = "Test CI"
always_trigger_paths = [".github/ci.toml", ".github/workflows/ci.yaml"]

[env]
NODE_VERSION = "26.13.1"

[toolchains.node]
name = "Setup Node"
uses = "$/.github/actions/setup-node"

[path_groups]
node = ["package.json"]

[[matrix_os]]
name = "ubuntu"
os = "ubuntu-latest"
"""


def _write_minimal_repo(root: Path, ci_toml_body: str) -> Path:
  (root / ".github" / "actions" / "setup-node").mkdir(parents=True, exist_ok=True)
  (root / ".github" / "workflows").mkdir(parents=True, exist_ok=True)
  (root / "src").mkdir(parents=True, exist_ok=True)
  (root / "package.json").write_text("{}\n", encoding="utf-8")
  (root / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  (root / ".github" / "workflows" / "ci.yaml").write_text("", encoding="utf-8")
  config_path = root / ".github" / "ci.toml"
  config_path.write_text(ci_toml_body, encoding="utf-8")
  return config_path


def test_config_rejects_invalid_dags_lanes_paths_timeouts_fetch_depth_and_env(
  tmp_path: Path,
) -> None:
  base_job = (
    '[[jobs]]\nid = "a"\nemoji = "🅰️"\ntoolchains = ["node"]\nstep_name = "A"\nrun = ["echo a"]\n'
  )
  second_job = (
    '[[jobs]]\nid = "b"\nemoji = "🅱️"\ntoolchains = ["node"]\n'
    'paths = ["src/**"]\nstep_name = "B"\nrun = ["echo b"]'
  )
  base_lane = '[[lanes]]\nid = "l1"\nemoji = "🚀"\nrunners = ["ubuntu"]\nchecks = ["a"]\n'
  lane_cycle_toml = "\n".join(
    [
      f'{base_job}paths = ["@node"]',
      second_job,
      '[[lanes]]\nid = "l1"\nemoji = "🚀"\nrunners = ["ubuntu"]\nneeds = ["l2"]\nchecks = ["a"]',
      '[[lanes]]\nid = "l2"\nemoji = "🚀"\nrunners = ["ubuntu"]\nneeds = ["l1"]\nchecks = ["b"]',
    ]
  )
  broken_toml = "\n".join(
    [
      "[toolchains.broken]",
      'name = "B"',
      'uses = "$/.github/actions/missing-action"',
      "[[jobs]]",
      'id = "a"',
      'emoji = "🅰️"',
      'toolchains = ["node", "broken"]',
      'paths = ["@node"]',
      'step_name = "A"',
      'run = ["echo a"]',
      base_lane,
    ]
  )
  legacy_toml = "\n".join(
    [
      "[toolchains.legacy]",
      'name = "L"',
      'uses = "./.github/actions/setup-node"',
      "[[jobs]]",
      'id = "a"',
      'emoji = "🅰️"',
      'toolchains = ["node", "legacy"]',
      'paths = ["@node"]',
      'step_name = "A"',
      'run = ["echo a"]',
      base_lane,
    ]
  )
  orphan_toml = "\n".join([f'{base_job}paths = ["@node"]', second_job, base_lane])
  duplicate_runner_check = "\n".join(
    [
      f'{base_job}paths = ["@node"]',
      base_lane,
      '[[lanes]]\nid = "l2"\nemoji = "🚀"\nrunners = ["ubuntu"]\nchecks = ["a"]',
    ]
  )
  cases: tuple[tuple[str, str], ...] = (
    (lane_cycle_toml, "Cycle detected in CI lane graph"),
    (f'{base_job}paths = ["@node"]\n', r"must declare at least one \[\[lanes\]\]"),
    (f'{base_job}os_matrix = true\npaths = ["@node"]\n{base_lane}', r"use \[\[lanes\]\]\.runners"),
    (
      f'{base_job}needs = ["missing"]\npaths = ["@node"]\n{base_lane}',
      r"use \[\[lanes\]\]\.needs or tool_deps instead",
    ),
    (f'{base_job}unknown_key = 1\npaths = ["@node"]\n{base_lane}', "unsupported key"),
    (
      f'{base_job}paths = ["@node"]\n{base_lane}os_matrix = true\n',
      "Lane 'l1' declares unsupported key",
    ),
    (f'{base_job}paths = ["src/**"]\n{base_lane}', "Unused path_groups"),
    (
      (
        '[toolchains.extra]\nname = "U"\nuses = "actions/checkout@v7"\n'
        f'{base_job}paths = ["@node"]\n{base_lane}'
      ),
      "Unused toolchains",
    ),
    (broken_toml, "missing-action"),
    (legacy_toml, "self-repository syntax"),
    (f'{base_job}paths = ["@node", "missing.json"]\n{base_lane}', "does not exist"),
    (
      f'{base_job}paths = ["@node"]\n{base_lane}timeout_minutes = 0\n',
      "timeout_minutes must be a positive integer",
    ),
    (
      f'{base_job}fetch_depth = -1\npaths = ["@node"]\n{base_lane}',
      "fetch_depth must be a non-negative integer",
    ),
    (
      f'{base_job}env = {{ BAD = 1 }}\npaths = ["@node"]\n{base_lane}',
      "env entries must map non-empty strings",
    ),
    (
      f'{base_job}targets = ["unknown"]\npaths = ["@node"]\n{base_lane}',
      "references unknown target",
    ),
    (
      f'{base_job}tool_deps = ["tarski"]\npaths = ["@node"]\n{base_lane}',
      "without a produces_tool producer",
    ),
    (orphan_toml, "Checks not assigned to any"),
    (duplicate_runner_check, "scheduled more than once on runner 'ubuntu'"),
    (
      (
        f'{base_job}paths = ["@node"]\n'
        '[[lanes]]\nid = "l1"\nemoji = "🚀"\nrunners = ["windows"]\nchecks = ["a"]\n'
      ),
      "unknown runner 'windows'",
    ),
  )
  for body, expected_error in cases:
    config_file = _write_minimal_repo(tmp_path, MINIMAL_TOML_HEADER + body)
    with pytest.raises(ValueError, match=expected_error):
      config.load_config(config_file, tmp_path)


def test_prebuilt_tool_handoff_and_cross_os_producer_validation(tmp_path: Path) -> None:
  _write_minimal_repo(tmp_path, MINIMAL_TOML_HEADER)
  project_toml = """
[[targets]]
id = "tarski"
stratum = "s0"
paths = ["package.json"]

[[targets]]
id = "app"
stratum = "s1"
paths = ["src/**"]
"""
  valid_ci = (
    MINIMAL_TOML_HEADER
    + """
[[matrix_os]]
name = "windows"
os = "windows-latest"

[[jobs]]
id = "check-s0"
emoji = "🏛️"
toolchains = ["node"]
produces_tool = "tarski"
targets = ["tarski"]
paths = ["@node"]
step_name = "S0"
run = ["echo s0"]

[[jobs]]
id = "check-thresholds"
emoji = "📏"
tool_deps = ["tarski"]
targets = ["app"]
step_name = "Thresholds"
run = ["tarski check-thresholds"]

[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-s0"]

[[lanes]]
id = "static-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-thresholds"]
"""
  )
  parsed = config.parse_config(valid_ci, repo_root=tmp_path, project_toml=project_toml)
  assert len(parsed.jobs) == 2
  assert parsed.jobs[1].toolchains == ()
  assert len(parsed.lanes) == 2
  legs = schema.expand_lane_legs(parsed)
  assert [leg.yaml_id for leg in legs] == ["s0-tarski", "static-tarski"]
  assert legs[0].dep_gates == ()
  assert legs[1].dep_gates == (schema.LaneDepGate(dep_yaml_id="s0-tarski", gate_output="check-s0"),)

  no_producer_ci = (
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "lint"
emoji = "✨"
toolchains = ["node"]
paths = ["@node"]
step_name = "Lint"
run = ["echo lint"]

[[jobs]]
id = "bad"
emoji = "📏"
tool_deps = ["tarski"]
targets = ["app"]
step_name = "Bad"
run = ["echo bad"]

[[lanes]]
id = "l1"
emoji = "🚀"
runners = ["ubuntu"]
checks = ["lint", "bad"]
"""
  )
  with pytest.raises(ValueError, match="empty toolchains without a prebuilt tool_deps producer"):
    config.parse_config(no_producer_ci, repo_root=tmp_path, project_toml=project_toml)

  unsupported_tool_ci = valid_ci.replace('produces_tool = "tarski"', 'produces_tool = "other-bin"')
  with pytest.raises(ValueError, match="unsupported produces_tool 'other-bin'"):
    config.parse_config(unsupported_tool_ci, repo_root=tmp_path, project_toml=project_toml)

  duplicate_producer_ci = (
    valid_ci
    + """
[[jobs]]
id = "check-s0-dup"
emoji = "🏛️"
toolchains = ["node"]
produces_tool = "tarski"
targets = ["tarski"]
step_name = "Dup"
run = ["echo dup"]
"""
  )
  with pytest.raises(ValueError, match="Duplicate produces_tool 'tarski'"):
    config.parse_config(duplicate_producer_ci, repo_root=tmp_path, project_toml=project_toml)

  missing_win_producer_ci = (
    valid_ci
    + """
[[lanes]]
id = "win-consumer"
emoji = "🔬"
runners = ["windows"]
checks = ["check-thresholds"]
"""
  )
  with pytest.raises(
    ValueError,
    match="consumes 'tarski' via 'check-thresholds', but no lane produces 'tarski'",
  ):
    config.parse_config(missing_win_producer_ci, repo_root=tmp_path, project_toml=project_toml)

  mixed_lane_ci = (
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-s0"
emoji = "🏛️"
toolchains = ["node"]
produces_tool = "tarski"
targets = ["tarski"]
paths = ["@node"]
step_name = "S0"
run = ["echo s0"]

[[jobs]]
id = "check-thresholds"
emoji = "📏"
tool_deps = ["tarski"]
targets = ["app"]
step_name = "Thresholds"
run = ["tarski check-thresholds"]

[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-s0", "check-thresholds"]
"""
  )
  with pytest.raises(
    ValueError,
    match="cannot mix 'tarski' producer 'check-s0' with consumer 'check-thresholds'",
  ):
    config.parse_config(mixed_lane_ci, repo_root=tmp_path, project_toml=project_toml)

  invalid_tier_ci = (
    valid_ci
    + """
[[jobs]]
id = "check-nightly"
emoji = "🧪"
tier = "nightly"
toolchains = ["node"]
targets = ["app"]
step_name = "Nightly"
run = ["echo nightly"]
"""
  )
  with pytest.raises(ValueError, match="Invalid tier 'nightly' on job 'check-nightly'"):
    config.parse_config(invalid_tier_ci, repo_root=tmp_path, project_toml=project_toml)


def test_root_linter_config_and_threshold_trigger_validation(tmp_path: Path) -> None:
  base_config = _write_minimal_repo(tmp_path, MINIMAL_TOML_HEADER)
  (tmp_path / ".cspell.json").write_text("{}\n", encoding="utf-8")
  missing_cspell = (
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-spelling"
emoji = "📖"
toolchains = ["node"]
paths = ["@node"]
step_name = "Spell"
run = ["npx cspell"]

[[lanes]]
id = "l1"
emoji = "🚀"
runners = ["ubuntu"]
checks = ["check-spelling"]
"""
  )
  base_config.write_text(missing_cspell, encoding="utf-8")
  with pytest.raises(ValueError, match=r"'\.cspell\.json'.*'check-spelling\.paths'"):
    config.load_config(base_config, tmp_path)

  (tmp_path / ".tombi.toml").write_text("line-width = 100\n", encoding="utf-8")
  missing_tombi = (
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-spelling"
emoji = "📖"
toolchains = ["node"]
paths = [".cspell.json", "@node"]
step_name = "Spell"
run = ["npx cspell"]

[[jobs]]
id = "check-lint-toml"
emoji = "👷"
toolchains = ["node"]
paths = ["@node"]
step_name = "Toml"
run = ["tombi lint"]

[[lanes]]
id = "l1"
emoji = "🚀"
runners = ["ubuntu"]
checks = ["check-spelling", "check-lint-toml"]
"""
  )
  base_config.write_text(missing_tombi, encoding="utf-8")
  with pytest.raises(ValueError, match=r"'\.tombi\.toml'.*'check-lint-toml\.paths'"):
    config.load_config(base_config, tmp_path)

  (tmp_path / ".custom.toml").write_text("k = 1\n", encoding="utf-8")
  (tmp_path / "tarski.toml").write_text(
    '[[thresholds]]\nfile = ".custom.toml"\nformat = "toml"\nkeys = ["k"]\n',
    encoding="utf-8",
  )
  valid_linters_missing_threshold = (
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-spelling"
emoji = "📖"
toolchains = ["node"]
paths = [".cspell.json", "@node"]
step_name = "Spell"
run = ["npx cspell"]

[[jobs]]
id = "check-lint-toml"
emoji = "👷"
toolchains = ["node"]
paths = [".tombi.toml", "@node"]
step_name = "Toml"
run = ["tombi lint"]
"""
  )
  two_check_lane = (
    '\n[[lanes]]\nid = "l1"\nemoji = "🚀"\nrunners = ["ubuntu"]\n'
    'checks = ["check-spelling", "check-lint-toml"]\n'
  )
  base_config.write_text(valid_linters_missing_threshold + two_check_lane, encoding="utf-8")
  with pytest.raises(ValueError, match=r"Threshold config '\.custom\.toml'"):
    config.load_config(base_config, tmp_path)

  (tmp_path / "knip.json").write_text("{}\n", encoding="utf-8")
  missing_knip_arch = (
    valid_linters_missing_threshold
    + """
[[jobs]]
id = "check-lint-ts"
emoji = "⚡"
toolchains = ["node"]
paths = ["knip.json", "@node"]
step_name = "TS"
run = ["npx knip"]

[[jobs]]
id = "check-architecture"
emoji = "🧭"
toolchains = ["node"]
paths = [".cspell.json", ".custom.toml", "@node"]
step_name = "Arch"
run = ["echo arch"]

[[lanes]]
id = "l1"
emoji = "🚀"
runners = ["ubuntu"]
checks = ["check-spelling", "check-lint-toml", "check-lint-ts", "check-architecture"]
"""
  )
  base_config.write_text(missing_knip_arch, encoding="utf-8")
  with pytest.raises(ValueError, match=r"'knip\.json'.*'check-architecture\.paths'"):
    config.load_config(base_config, tmp_path)

  missing_threshold_owner = (
    valid_linters_missing_threshold
    + """
[[jobs]]
id = "check-architecture"
emoji = "🧭"
toolchains = ["node"]
paths = [".cspell.json", ".custom.toml", "knip.json", "@node"]
step_name = "Arch"
run = ["echo arch"]

[[jobs]]
id = "check-thresholds"
emoji = "📏"
toolchains = ["node"]
paths = ["@node"]
step_name = "Thresholds"
run = ["echo thresholds"]

[[lanes]]
id = "l1"
emoji = "🚀"
runners = ["ubuntu"]
checks = ["check-spelling", "check-lint-toml", "check-architecture", "check-thresholds"]
"""
  )
  base_config.write_text(missing_threshold_owner, encoding="utf-8")
  with pytest.raises(ValueError, match=r"'\.custom\.toml'.*'check-thresholds\.paths'"):
    config.load_config(base_config, tmp_path)


@pytest.mark.live_repo
def test_cspell_config_triggers_spelling_without_ts_lint() -> None:
  live_config = config.load_config()
  plan = detect.evaluate_changes(live_config, "pull_request", (".cspell.json",))
  by_id = {item.job.id: item.run for item in plan.decisions}
  assert by_id["check-spelling"] is True
  assert by_id["check-architecture"] is True
  assert by_id["check-lint-ts"] is False
  assert by_id["check-tarski"] is False

  knip_by_id = {
    item.job.id: item.run
    for item in detect.evaluate_changes(live_config, "pull_request", ("knip.json",)).decisions
  }
  assert knip_by_id["check-lint-ts"] is True
  assert knip_by_id["check-architecture"] is True

  clippy_by_id = {
    item.job.id: item.run
    for item in detect.evaluate_changes(live_config, "pull_request", (".clippy.toml",)).decisions
  }
  assert clippy_by_id["check-thresholds"] is True
  assert clippy_by_id["check-lint-wasm"] is True


def test_conftest_isolates_unmarked_tests_from_live_repo_root() -> None:
  real_root = Path(__file__).resolve().parents[3]
  assert Path.cwd() != real_root
  assert Path.cwd() == config.REPO_ROOT
  assert Path.cwd() / ".github" / "ci.toml" == config.DEFAULT_CONFIG_PATH
  with pytest.raises(FileNotFoundError):
    config.load_config()

  relative_tarski = "tools/tarski/target/debug/tarski"
  if os.environ.get("_TARSKI_REL_PROBE") == "1":
    assert os.environ["TARSKI_BIN"] == str(real_root / relative_tarski)
    return

  probe = subprocess.run(
    [
      sys.executable,
      "-m",
      "pytest",
      "-q",
      "-o",
      "addopts=",
      "-k",
      "test_conftest_isolates_unmarked_tests_from_live_repo_root",
      str(Path(__file__).resolve()),
    ],
    cwd=real_root,
    env={**os.environ, "TARSKI_BIN": relative_tarski, "_TARSKI_REL_PROBE": "1"},
    check=False,
    capture_output=True,
    text=True,
  )
  assert probe.returncode == 0, probe.stdout + probe.stderr


def test_rust_toolchain_projection_rejects_manual_env_or_missing_manifest(
  tmp_path: Path,
) -> None:
  _write_minimal_repo(tmp_path, "")
  for action in ("setup-rust", "setup-tarski"):
    action_dir = tmp_path / ".github" / "actions" / action
    action_dir.mkdir(parents=True, exist_ok=True)
    (action_dir / "action.yaml").write_text(f"name: {action}\n", encoding="utf-8")

  missing_rust_ci = (
    MINIMAL_TOML_HEADER
    + """
[toolchains.rust]
name = "Setup Rust"
uses = "$/.github/actions/setup-rust"

[[jobs]]
id = "lint"
emoji = "🦀"
toolchains = ["node", "rust"]
paths = ["@node"]
step_name = "Lint"
run = ["echo ok"]

[[lanes]]
id = "rust"
emoji = "🦀"
runners = ["ubuntu"]
checks = ["lint"]
"""
  )
  with pytest.raises(ValueError, match=r"rust-toolchain\.toml is missing"):
    config.parse_config(missing_rust_ci, repo_root=tmp_path, project_toml="")

  missing_tarski_ci = missing_rust_ci.replace("setup-rust", "setup-tarski")
  with pytest.raises(ValueError, match=r"rust-toolchain\.toml is missing"):
    config.parse_config(missing_tarski_ci, repo_root=tmp_path, project_toml="")

  toolchain_file = tmp_path / "rust-toolchain.toml"
  toolchain_file.write_text('[toolchain]\nchannel = ""\n', encoding="utf-8")
  with pytest.raises(ValueError, match=r"\[toolchain\]\.channel must be a non-empty string"):
    config.parse_config(missing_rust_ci, repo_root=tmp_path, project_toml="")

  toolchain_file.write_text(
    '[toolchain]\nchannel = "1.100.1"\ncomponents = "clippy"\n',
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match=r"\[toolchain\]\.components must be a list"):
    config.parse_config(missing_rust_ci, repo_root=tmp_path, project_toml="")

  toolchain_file.write_text('[toolchain]\nchannel = "1.100.1"\n', encoding="utf-8")
  manual_env_ci = missing_rust_ci.replace(
    'NODE_VERSION = "26.13.1"',
    'NODE_VERSION = "26.13.1"\nRUST_STABLE_TOOLCHAIN = "1.100.1"',
  )
  with pytest.raises(ValueError, match=r"must not declare env\.RUST_STABLE_TOOLCHAIN"):
    config.parse_config(manual_env_ci, repo_root=tmp_path, project_toml="")
