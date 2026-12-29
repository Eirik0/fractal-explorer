"""Live-repository 4-way toolchain, lockfile, cache-warm, and action SHA-pinning parity tests."""

from pathlib import Path
from typing import cast

import pytest

from tools.ci import config, decoders, generator


REQUIRED_MISE_PLATFORMS = ("linux-arm64", "linux-x64", "macos-arm64", "windows-x64")
MIN_JUST_VERSION = (1, 57, 0)
SHA1_HEX_LENGTH = 40
HEX_LOWER_CHARS = frozenset("0123456789abcdef")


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
  parts = ref.split("/")
  return (
    bool(at)
    and len(parts) in {2, 3}
    and all(bool(part) and "@" not in part for part in parts)
    and len(sha) == SHA1_HEX_LENGTH
    and all(char in HEX_LOWER_CHARS for char in sha)
  )


def _parse_semver(version: str) -> tuple[int, int, int]:
  major, minor, patch = version.split(".")
  return int(major), int(minor), int(patch)


def _index_mise_lock(lock_path: Path) -> dict[str, dict[str, object]]:
  raw_lock = decoders.load_toml_object(lock_path.read_text(encoding="utf-8"))
  raw_tools = cast("dict[str, list[dict[str, object]]]", raw_lock["tools"])
  return {str(entry["backend"]): entry for entries in raw_tools.values() for entry in entries}


@pytest.mark.live_repo
def test_setup_rust_action_is_declarative_and_projects_rust_toolchain_toml(
  tmp_path: Path,
) -> None:
  setup_rust_text = (
    config.REPO_ROOT / ".github" / "actions" / "setup-rust" / "action.yaml"
  ).read_text(encoding="utf-8")
  assert "rust-toolchain.toml" not in setup_rust_text
  assert "shell: bash" not in setup_rust_text
  assert "steps.resolve" not in setup_rust_text
  expected_toolchain_input = (
    "  toolchain:\n    description: Rust toolchain channel or pinned date\n    required: true\n"
  )
  assert expected_toolchain_input in setup_rust_text
  assert "toolchain: ${{ inputs.toolchain }}" in setup_rust_text
  assert "components: ${{ inputs.components }}" in setup_rust_text
  assert "targets: ${{ inputs.targets }}" in setup_rust_text
  assert "RUSTUP_TOOLCHAIN: ${{ inputs.toolchain }}" in setup_rust_text

  setup_tarski_text = (
    config.REPO_ROOT / ".github" / "actions" / "setup-tarski" / "action.yaml"
  ).read_text(encoding="utf-8")
  assert "toolchain: ${{ inputs.toolchain }}" in setup_tarski_text
  assert "RUSTUP_TOOLCHAIN: ${{ inputs.toolchain }}" in setup_tarski_text
  assert "TARSKI_MODE: ${{ inputs.mode }}" in setup_tarski_text
  assert "TARSKI_TOOLCHAIN: ${{ inputs.toolchain }}" in setup_tarski_text
  assert "components:" not in setup_tarski_text
  assert "targets:" not in setup_tarski_text

  for action in ("setup-rust", "setup-tarski"):
    action_dir = tmp_path / ".github" / "actions" / action
    action_dir.mkdir(parents=True)
    (action_dir / "action.yaml").write_text(f"name: {action}\n", encoding="utf-8")
  (tmp_path / ".github" / "ci.toml").write_text("", encoding="utf-8")
  (tmp_path / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
  (tmp_path / "rust-toolchain.toml").write_text(
    '[toolchain]\nchannel = "1.100.1"\ncomponents = [\n  "clippy",\n  "rustfmt",\n]\n'
    'targets = [\n  "wasm32-unknown-unknown",\n]\n',
    encoding="utf-8",
  )
  parsed = config.parse_config(
    """
name = "Projection CI"
always_trigger_paths = [".github/ci.toml"]

[env]
CARGO_TERM_COLOR = "always"

[toolchains.rust]
name = "Setup Rust"
uses = "$/.github/actions/setup-rust"

[toolchains.rust-extra]
name = "Setup Rust Extra"
uses = "$/.github/actions/setup-rust"
with = { components = "llvm-tools-preview", cache = "false" }

[toolchains.rust-nightly]
name = "Setup Nightly"
uses = "$/.github/actions/setup-rust"
with = { toolchain = "nightly-2026-12-03", components = "miri", cache = "false" }

[toolchains.warm-tarski]
name = "Warm tarski"
uses = "$/.github/actions/setup-tarski"
with = { toolchain = "", save-cargo-cache = "true" }

[[matrix_os]]
name = "ubuntu"
os = "ubuntu-latest"

[[jobs]]
id = "check-s0"
emoji = "🏛️"
toolchains = ["rust", "rust-extra", "rust-nightly"]
produces_tool = "tarski"
paths = ["Cargo.toml"]
step_name = "S0"
run = ["echo ok"]

[[jobs]]
id = "check-consumer"
emoji = "📏"
tool_deps = ["tarski"]
paths = ["Cargo.toml"]
step_name = "Consumer"
run = ["echo ok"]

[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-s0"]

[[lanes]]
id = "tarski"
emoji = "🧭"
runners = ["ubuntu"]
checks = ["check-consumer"]

[cache_warm]
name = "Cache Warm"
branches = ["main"]
env = ["RUST_STABLE_TOOLCHAIN"]
paths = ["Cargo.toml", "rust-toolchain.toml"]

[[cache_warm.jobs]]
id = "warm-tarski"
emoji = "🍳"
runners = ["ubuntu"]
toolchains = ["warm-tarski"]
""",
    repo_root=tmp_path,
    project_toml="",
  )
  assert parsed.env["RUST_STABLE_TOOLCHAIN"] == "1.100.1"
  by_id = {toolchain.id: toolchain.with_args for toolchain in parsed.jobs[0].toolchains}
  assert by_id["rust"] == {
    "toolchain": "${{ env.RUST_STABLE_TOOLCHAIN }}",
    "components": "clippy,rustfmt",
    "targets": "wasm32-unknown-unknown",
  }
  assert by_id["rust-extra"] == {
    "toolchain": "${{ env.RUST_STABLE_TOOLCHAIN }}",
    "components": "llvm-tools-preview,clippy,rustfmt",
    "targets": "wasm32-unknown-unknown",
    "cache": "false",
  }
  assert by_id["rust-nightly"] == {
    "toolchain": "nightly-2026-12-03",
    "components": "miri",
    "cache": "false",
  }
  rendered_ci = generator.render_workflow(parsed)
  assert "RUST_STABLE_TOOLCHAIN: 1.100.1\n" in rendered_ci
  assert (
    "uses: $/.github/actions/setup-tarski\n        with:\n"
    "          toolchain: ${{ env.RUST_STABLE_TOOLCHAIN }}\n" in rendered_ci
  )
  rendered_warm = generator.render_cache_warm_workflow(parsed)
  assert "RUST_STABLE_TOOLCHAIN: 1.100.1\n" in rendered_warm
  assert (
    "uses: $/.github/actions/setup-tarski\n        with:\n"
    "          toolchain: ${{ env.RUST_STABLE_TOOLCHAIN }}\n"
    '          save-cargo-cache: "true"\n' in rendered_warm
  )


@pytest.mark.live_repo
def test_four_way_exact_semver_toolchain_and_lockfile_parity() -> None:
  live_config = config.load_config()
  rust_toolchain = decoders.load_toml_object(
    (config.REPO_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
  )
  toolchain_table = cast("dict[str, object]", rust_toolchain["toolchain"])
  rust_channel = str(toolchain_table["channel"])
  assert _is_exact_semver(rust_channel)
  assert "wasm32-unknown-unknown" in cast("list[str]", toolchain_table["targets"])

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
  assert (
    live_config.env["RUST_STABLE_TOOLCHAIN"] == rust_channel == release_env["RUST_STABLE_TOOLCHAIN"]
  )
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
def test_cache_warm_workflow_toolchain_and_cache_key_parity() -> None:
  live_config = config.load_config()
  assert live_config.cache_warm is not None
  cache_warm_path = config.REPO_ROOT / ".github" / "workflows" / "cache-warm.yaml"
  cache_warm_env = _extract_top_level_yaml_env(cache_warm_path)
  assert live_config.env["NODE_VERSION"] == cache_warm_env["NODE_VERSION"]
  assert live_config.env["PLAYWRIGHT_VERSION"] == cache_warm_env["PLAYWRIGHT_VERSION"]
  assert live_config.env["PYTHON_VERSION"] == cache_warm_env["PYTHON_VERSION"]
  assert live_config.env["RUST_NIGHTLY_TOOLCHAIN"] == cache_warm_env["RUST_NIGHTLY_TOOLCHAIN"]
  assert live_config.env["RUST_STABLE_TOOLCHAIN"] == cache_warm_env["RUST_STABLE_TOOLCHAIN"]

  cache_warm_normalized = " ".join(cache_warm_path.read_text(encoding="utf-8").split())
  toolchain_map = {
    toolchain.id: toolchain for job in live_config.jobs for toolchain in job.toolchains
  }
  assert toolchain_map["cache-miri-sysroot"].with_args["key"] in cache_warm_normalized
  assert toolchain_map["cache-wasm-build-std"].with_args["key"] in cache_warm_normalized

  cache_shas = {
    toolchain.uses.partition("@")[2]
    for toolchain in toolchain_map.values()
    if toolchain.uses.startswith("actions/cache@")
  }
  assert len(cache_shas) == 1
  for action_name in ("setup-tarski", "setup-playwright"):
    action_text = (
      config.REPO_ROOT / ".github" / "actions" / action_name / "action.yaml"
    ).read_text(encoding="utf-8")
    action_cache_shas = {
      target.partition("@")[2]
      for line in action_text.splitlines()
      if (target := _extract_uses_target(line)) is not None and target.startswith("actions/cache/")
    }
    assert action_cache_shas == cache_shas

  miri_lane = next(lane for lane in live_config.lanes if lane.id == "miri")
  warm_miri_cache = next(
    cache
    for job in live_config.cache_warm.jobs
    for cache in job.caches
    if cache.toolchain.id == "cache-miri-sysroot"
  )
  assert miri_lane.env["MIRI_SYSROOT"] == warm_miri_cache.env["MIRI_SYSROOT"]

  e2e_lane = next(lane for lane in live_config.lanes if lane.id == "deep-browser")
  assert e2e_lane.env["PLAYWRIGHT_BROWSERS_PATH"] == "${{ github.workspace }}/.cache/ms-playwright"


@pytest.mark.live_repo
def test_playwright_version_matches_locked_dev_dependency() -> None:
  live_config = config.load_config()
  package_lock = decoders.load_json_object(
    (config.REPO_ROOT / "package-lock.json").read_text(encoding="utf-8")
  )
  lock_packages = cast("dict[str, dict[str, object]]", package_lock["packages"])
  locked_playwright = str(lock_packages["node_modules/playwright-core"]["version"])
  assert _is_exact_semver(locked_playwright)
  assert live_config.env["PLAYWRIGHT_VERSION"] == locked_playwright


@pytest.mark.live_repo
def test_action_sha_pinning_and_timeouts() -> None:
  live_config = config.load_config()
  for lane in live_config.lanes:
    assert lane.timeout_minutes >= 1
  for job in live_config.jobs:
    for toolchain in job.toolchains:
      if not toolchain.uses.startswith("$/"):
        assert _is_pinned_action(toolchain.uses)

  yaml_paths = (
    *sorted((config.REPO_ROOT / ".github" / "actions").glob("*/action.yaml")),
    *sorted((config.REPO_ROOT / ".github" / "workflows").glob("*.yaml")),
  )
  for yaml_path in yaml_paths:
    for line in yaml_path.read_text(encoding="utf-8").splitlines():
      uses_target = _extract_uses_target(line)
      if uses_target is not None and not uses_target.startswith("$/"):
        assert _is_pinned_action(uses_target), f"Unpinned action in {yaml_path}: {uses_target}"
