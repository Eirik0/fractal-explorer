"""Unit and property tests for tools.ci.config, Target-DAG rules, and 4-way toolchain pins."""

import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci import config, decoders, detect


REQUIRED_MISE_PLATFORMS = ("linux-arm64", "linux-x64", "macos-arm64", "windows-x64")
MIN_JUST_VERSION = (1, 57, 0)
SHA1_HEX_LENGTH = 40
HEX_LOWER_CHARS = frozenset("0123456789abcdef")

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


def _extract_top_level_yaml_env(workflow_path: Path) -> dict[str, str]:
  env_map: dict[str, str] = {}
  in_env = False
  for line in workflow_path.read_text(encoding="utf-8").splitlines():
    if line == "env:":
      in_env = True
      continue
    if not in_env or not line.strip() or line.lstrip().startswith("#"):
      continue
    if not line.startswith("  "):
      break
    key, _, raw_value = line.strip().partition(":")
    env_map[key.strip()] = raw_value.strip().strip('"')
  return env_map


def _is_exact_semver(version: str) -> bool:
  parts = version.split(".")
  return len(parts) == 3 and all(part.isascii() and part.isdigit() for part in parts)


def _is_exact_py_dep(spec: str) -> bool:
  name, separator, version = spec.partition("==")
  valid_name = bool(name) and all(
    char.isascii() and (char.islower() or char.isdigit() or char == "-") for char in name
  )
  return bool(separator) and valid_name and _is_exact_semver(version)


def _extract_uses_target(line: str) -> str | None:
  stripped = line.lstrip()
  if stripped.startswith("-"):
    stripped = stripped[1:].lstrip()
  if not stripped.startswith("uses:"):
    return None
  rest = stripped.removeprefix("uses:").split("#", 1)[0].strip()
  return rest.split()[0] if rest else None


def _is_pinned_action(target: str) -> bool:
  ref, at, sha = target.partition("@")
  owner, slash, action = ref.partition("/")
  return (
    bool(at and slash and owner and action and "@" not in action)
    and len(sha) == SHA1_HEX_LENGTH
    and all(char in HEX_LOWER_CHARS for char in sha)
  )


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


def _parse_semver(version: str) -> tuple[int, int, int]:
  major, minor, patch = version.split(".")
  return int(major), int(minor), int(patch)


def _index_mise_lock(lock_path: Path) -> dict[str, dict[str, object]]:
  raw_lock = decoders.load_toml_object(lock_path.read_text(encoding="utf-8"))
  raw_tools = cast("dict[str, list[dict[str, object]]]", raw_lock["tools"])
  return {str(entry["backend"]): entry for entries in raw_tools.values() for entry in entries}


def _find_bash_binary() -> str | None:
  if os.name != "nt":
    return shutil.which("bash")
  roots: list[Path] = []
  git_exe = shutil.which("git")
  if git_exe is not None:
    roots.extend(Path(git_exe).resolve().parents)
  exec_process = subprocess.run(["git", "--exec-path"], check=False, capture_output=True, text=True)
  if exec_process.returncode == 0 and exec_process.stdout.strip():
    roots.extend(Path(exec_process.stdout.strip()).resolve().parents)
  for parent in roots:
    for relative_path in ("bin/bash.exe", "usr/bin/bash.exe"):
      candidate = parent / relative_path
      if candidate.is_file():
        return str(candidate)
  return None


def _extract_setup_rust_resolve_script(action_text: str) -> str:
  marker = "      run: |\n"
  start = action_text.index(marker) + len(marker)
  lines: list[str] = []
  for raw_line in action_text[start:].splitlines():
    if raw_line.startswith("        "):
      lines.append(raw_line.removeprefix("        "))
    elif raw_line.strip():
      break
  return "\n".join(lines) + "\n"


@pytest.mark.live_repo
def test_setup_rust_action_resolves_single_and_multiline_rust_toolchain_toml(
  tmp_path: Path,
) -> None:
  bash_bin = _find_bash_binary()
  assert bash_bin is not None
  action_text = (config.REPO_ROOT / ".github" / "actions" / "setup-rust" / "action.yaml").read_text(
    encoding="utf-8"
  )
  script = _extract_setup_rust_resolve_script(action_text)

  rust_toolchain = decoders.load_toml_object(
    (config.REPO_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
  )
  toolchain_table = cast("dict[str, object]", rust_toolchain["toolchain"])
  expected_channel = str(toolchain_table["channel"])

  live_out = tmp_path / "live_out.txt"
  live_result = subprocess.run(
    [bash_bin, "-c", script],
    cwd=config.REPO_ROOT,
    env={
      **os.environ,
      "INPUT_TOOLCHAIN": "",
      "INPUT_COMPONENTS": "rustfmt",
      "INPUT_TARGETS": "",
      "GITHUB_OUTPUT": str(live_out),
    },
    check=False,
    capture_output=True,
    text=True,
  )
  assert live_result.returncode == 0, live_result.stderr
  assert live_out.read_text(encoding="utf-8").splitlines() == [
    f"toolchain={expected_channel}",
    "components=rustfmt,clippy",
    "targets=wasm32-unknown-unknown",
  ]

  nightly_out = tmp_path / "nightly_out.txt"
  nightly_result = subprocess.run(
    [bash_bin, "-c", script],
    cwd=config.REPO_ROOT,
    env={
      **os.environ,
      "INPUT_TOOLCHAIN": "nightly-2026-12-03",
      "INPUT_COMPONENTS": "miri,rust-src",
      "INPUT_TARGETS": "wasm32-unknown-unknown",
      "GITHUB_OUTPUT": str(nightly_out),
    },
    check=False,
    capture_output=True,
    text=True,
  )
  assert nightly_result.returncode == 0, nightly_result.stderr
  assert nightly_out.read_text(encoding="utf-8").splitlines() == [
    "toolchain=nightly-2026-12-03",
    "components=miri,rust-src",
    "targets=wasm32-unknown-unknown",
  ]

  multi_dir = tmp_path / "multiline"
  multi_dir.mkdir()
  (multi_dir / "rust-toolchain.toml").write_text(
    '[toolchain]\nchannel = "1.100.1"\ncomponents = [\n  "clippy",\n  "miri",\n]\n'
    'targets = [\n  "wasm32-unknown-unknown",\n]\n',
    encoding="utf-8",
  )
  multi_out = tmp_path / "multi_out.txt"
  multi_result = subprocess.run(
    [bash_bin, "-c", script],
    cwd=multi_dir,
    env={
      **os.environ,
      "INPUT_TOOLCHAIN": "",
      "INPUT_COMPONENTS": "",
      "INPUT_TARGETS": "",
      "GITHUB_OUTPUT": str(multi_out),
    },
    check=False,
    capture_output=True,
    text=True,
  )
  assert multi_result.returncode == 0, multi_result.stderr
  assert multi_out.read_text(encoding="utf-8").splitlines() == [
    "toolchain=1.100.1",
    "components=clippy,miri",
    "targets=wasm32-unknown-unknown",
  ]


@pytest.mark.live_repo
def test_four_way_exact_semver_toolchain_and_lockfile_parity() -> None:
  live_config = config.load_config()
  rust_toolchain = decoders.load_toml_object(
    (config.REPO_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
  )
  toolchain_table = cast("dict[str, object]", rust_toolchain["toolchain"])
  assert _is_exact_semver(str(toolchain_table["channel"]))
  assert "wasm32-unknown-unknown" in cast("list[str]", toolchain_table["targets"])

  setup_rust_text = (
    config.REPO_ROOT / ".github" / "actions" / "setup-rust" / "action.yaml"
  ).read_text(encoding="utf-8")
  expected_toolchain_input = (
    "  toolchain:\n"
    "    description: Rust toolchain channel or pinned date (empty inherits rust-toolchain.toml)\n"
    "    required: false\n"
    '    default: ""\n'
  )
  assert expected_toolchain_input in setup_rust_text
  assert "toolchain: ${{ steps.resolve.outputs.toolchain }}" in setup_rust_text
  assert "components: ${{ steps.resolve.outputs.components }}" in setup_rust_text
  assert "targets: ${{ steps.resolve.outputs.targets }}" in setup_rust_text

  mise_config = decoders.load_toml_object(
    (config.REPO_ROOT / "mise.toml").read_text(encoding="utf-8")
  )
  mise_settings = cast("dict[str, object]", mise_config["settings"])
  assert mise_settings["lockfile"] is True
  assert (
    tuple(sorted(cast("list[str]", mise_settings["lockfile_platforms"]))) == REQUIRED_MISE_PLATFORMS
  )
  assert cast("dict[str, object]", mise_settings["python"])["compile"] is False

  mise_tools = cast("dict[str, str]", mise_config["tools"])
  for tool_id, version in mise_tools.items():
    assert _is_exact_semver(version), f"Non-exact semver for '{tool_id}': {version}"
  assert _parse_semver(mise_tools["aqua:casey/just"]) >= MIN_JUST_VERSION

  lock_by_backend = _index_mise_lock(config.REPO_ROOT / "mise.lock")
  assert set(lock_by_backend) == set(mise_tools)
  for backend, expected_version in mise_tools.items():
    locked_entry = lock_by_backend[backend]
    assert locked_entry["version"] == expected_version
    for platform in REQUIRED_MISE_PLATFORMS:
      plat_table = cast("dict[str, str]", locked_entry[f"platforms.{platform}"])
      assert plat_table["checksum"].startswith("sha256:")
      assert plat_table["url"].startswith("https://")

  release_env = _extract_top_level_yaml_env(
    config.REPO_ROOT / ".github" / "workflows" / "release.yaml"
  )
  assert live_config.env["NODE_VERSION"] == mise_tools["core:node"] == release_env["NODE_VERSION"]
  assert (
    live_config.env["PYTHON_VERSION"] == mise_tools["core:python"] == release_env["PYTHON_VERSION"]
  )
  assert live_config.env["RUST_NIGHTLY_TOOLCHAIN"] == release_env["RUST_NIGHTLY_TOOLCHAIN"]
  assert live_config.env["UV_VERSION"] == mise_tools["aqua:astral-sh/uv"]

  installed_tools = {
    toolchain.with_args["tool"].split("@", 1)[0]: toolchain.with_args["tool"].split("@", 1)[1]
    for job in live_config.jobs
    for toolchain in job.toolchains
    if "@" in toolchain.with_args.get("tool", "")
  }
  assert set(installed_tools) == {"cargo-deny", "cargo-mutants", "cargo-nextest", "just"}
  assert installed_tools["cargo-deny"] == mise_tools["aqua:EmbarkStudios/cargo-deny"]
  assert installed_tools["cargo-nextest"] == mise_tools["aqua:nextest-rs/nextest/cargo-nextest"]
  assert installed_tools["just"] == mise_tools["aqua:casey/just"]
  assert _is_exact_semver(installed_tools["cargo-mutants"])

  pyproject = decoders.load_toml_object(
    (config.REPO_ROOT / "pyproject.toml").read_text(encoding="utf-8")
  )
  dev_deps = cast("list[str]", cast("dict[str, object]", pyproject["dependency-groups"])["dev"])
  for dep in dev_deps:
    assert _is_exact_py_dep(dep)

  tarski_cargo = decoders.load_toml_object(
    (config.REPO_ROOT / "tools" / "tarski" / "Cargo.toml").read_text(encoding="utf-8")
  )
  tarski_version = str(
    cast("dict[str, object]", cast("dict[str, object]", tarski_cargo["workspace"])["package"])[
      "version"
    ]
  )
  vscode_package = decoders.load_json_object(
    (config.REPO_ROOT / "tools" / "vscode-tarski" / "package.json").read_text(encoding="utf-8")
  )
  assert _is_exact_semver(tarski_version)
  assert vscode_package["version"] == tarski_version


@pytest.mark.live_repo
def test_action_sha_pinning_and_timeouts() -> None:
  live_config = config.load_config()
  for job in live_config.jobs:
    assert job.timeout_minutes >= 1
    for toolchain in job.toolchains:
      if not toolchain.uses.startswith("$/"):
        assert _is_pinned_action(toolchain.uses)

  for action_yaml in sorted((config.REPO_ROOT / ".github" / "actions").glob("*/action.yaml")):
    for line in action_yaml.read_text(encoding="utf-8").splitlines():
      uses_target = _extract_uses_target(line)
      if uses_target is not None and not uses_target.startswith("$/"):
        assert _is_pinned_action(uses_target)


def test_config_rejects_invalid_dags_paths_timeouts_fetch_depth_and_env(tmp_path: Path) -> None:
  base_job = (
    '[[jobs]]\nid = "a"\nemoji = "🅰️"\ntoolchains = ["node"]\nstep_name = "A"\nrun = ["echo a"]\n'
  )
  cycle_toml = "\n".join(
    [
      f'{base_job}needs = ["b"]',
      'paths = ["@node"]',
      "[[jobs]]",
      'id = "b"',
      'emoji = "🅱️"',
      'toolchains = ["node"]',
      'needs = ["a"]',
      'paths = ["src/**"]',
      'step_name = "B"',
      'run = ["echo b"]',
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
    ]
  )
  cases: tuple[tuple[str, str], ...] = (
    (cycle_toml, "Cycle detected"),
    (f'{base_job}paths = ["src/**"]\n', "Unused path_groups"),
    (
      (
        '[toolchains.extra]\nname = "U"\nuses = "actions/checkout@v7"\n'
        f'{base_job}paths = ["@node"]\n'
      ),
      "Unused toolchains",
    ),
    (broken_toml, "missing-action"),
    (legacy_toml, "self-repository syntax"),
    (f'{base_job}paths = ["@node", "missing.json"]\n', "does not exist"),
    (f'{base_job}needs = ["missing"]\npaths = ["@node"]\n', "depends on unknown job"),
    (
      f'{base_job}timeout_minutes = 0\npaths = ["@node"]\n',
      "timeout_minutes must be a positive integer",
    ),
    (
      f'{base_job}fetch_depth = -1\npaths = ["@node"]\n',
      "fetch_depth must be a non-negative integer",
    ),
    (
      f'{base_job}env = {{ BAD = 1 }}\npaths = ["@node"]\n',
      "env entries must map non-empty strings",
    ),
    (
      f'{base_job}targets = ["unknown"]\npaths = ["@node"]\n',
      "references unknown target",
    ),
    (
      f'{base_job}tool_deps = ["tarski"]\npaths = ["@node"]\n',
      "without depending on its producer job",
    ),
  )
  for body, expected_error in cases:
    config_file = _write_minimal_repo(tmp_path, MINIMAL_TOML_HEADER + body)
    with pytest.raises(ValueError, match=expected_error):
      config.load_config(config_file, tmp_path)


def test_target_dag_validation_and_zero_toolchain_prebuilt_handoff(tmp_path: Path) -> None:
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
toolchains = []
tool_deps = ["tarski"]
needs = ["check-s0"]
targets = ["app"]
step_name = "Thresholds"
run = ["tarski check-thresholds"]
"""
  )
  parsed = config.parse_config(valid_ci, repo_root=tmp_path, project_toml=project_toml)
  assert len(parsed.jobs) == 2
  assert parsed.jobs[1].toolchains == ()

  cycle_project = """
[[targets]]
id = "a"
stratum = "s0"
paths = ["package.json"]
deps = ["b"]

[[targets]]
id = "b"
stratum = "s0"
paths = ["src/**"]
deps = ["a"]
"""
  with pytest.raises(ValueError, match=r"Cycle detected in project\.toml Target-DAG"):
    config.parse_config(valid_ci, repo_root=tmp_path, project_toml=cycle_project)

  bad_stratum_edge = """
[[targets]]
id = "tool"
stratum = "s0"
paths = ["package.json"]

[[targets]]
id = "runtime"
stratum = "s1"
paths = ["src/**"]
deps = ["tool"]
"""
  with pytest.raises(ValueError, match="Stratum 's1' target 'runtime' cannot depend on"):
    config.parse_config(valid_ci, repo_root=tmp_path, project_toml=bad_stratum_edge)

  art_cycle_project = """
[[targets]]
id = "a"
stratum = "s1"
paths = ["package.json"]
artifact_deps = ["b"]

[[targets]]
id = "b"
stratum = "s1"
paths = ["src/**"]
deps = ["a"]
"""
  with pytest.raises(ValueError, match=r"Cycle detected in project\.toml Target-DAG"):
    config.parse_config(valid_ci, repo_root=tmp_path, project_toml=art_cycle_project)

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
toolchains = []
tool_deps = ["tarski"]
targets = ["app"]
step_name = "Bad"
run = ["echo bad"]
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

  matrix_mismatch_ci = valid_ci.replace(
    'id = "check-thresholds"\n', 'id = "check-thresholds"\nos_matrix = true\n'
  )
  with pytest.raises(
    ValueError, match="os_matrix job 'check-thresholds' depends on non-os_matrix produces_tool job"
  ):
    config.parse_config(matrix_mismatch_ci, repo_root=tmp_path, project_toml=project_toml)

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
  base_config.write_text(valid_linters_missing_threshold, encoding="utf-8")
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


def test_conftest_isolates_unmarked_tests_from_live_repo_root() -> None:
  real_root = Path(__file__).resolve().parents[2]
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


@settings(max_examples=40)
@given(
  bad_pattern=st.one_of(
    st.just(""),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"./{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"/{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"{s}/"),
    st.text(min_size=1, max_size=12, alphabet="abc_-").map(lambda s: f"src\\{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc_-").map(lambda s: f"src/*.{{{s},ts}}"),
  )
)
def test_validate_pattern_rejects_non_canonical_or_brace_globs(bad_pattern: str) -> None:
  escaped_pattern = bad_pattern.replace("\\", "\\\\")
  raw_toml = (
    f'name = "CI"\nalways_trigger_paths = ["{escaped_pattern}"]\n[env]\nK = "1"\n'
    '[toolchains.node]\nname = "Node"\nuses = "actions/checkout@v7"\n'
    '[[matrix_os]]\nname = "Linux"\nos = "ubuntu-latest"\n[[jobs]]\nid = "j"\n'
    'emoji = "x"\ntoolchains = ["node"]\npaths = ["justfile"]\n'
    'step_name = "Run"\nrun = ["echo ok"]\n'
  )
  with pytest.raises(ValueError, match=r"(Non-canonical CI path|Unsupported glob syntax)"):
    config.parse_config(raw_toml, repo_root=Path.cwd(), project_toml="")
