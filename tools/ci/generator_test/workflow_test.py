"""Unit and property tests for workflow rendering, lane packing, and cache-warm sync."""

import io
import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci import config, generator, schema


MINIMAL_TOML_HEADER = """
name = "Test CI"
always_trigger_paths = [".github/ci.toml"]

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


def _extract_job_block(rendered_yaml: str, job_id: str) -> str:
  return rendered_yaml.split(f"\n  {job_id}:\n", 1)[1].split("\n\n  ", 1)[0]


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


@pytest.mark.live_repo
def test_render_workflow_lane_packing_invariants() -> None:
  live_config = config.load_config()
  legs = schema.expand_lane_legs(live_config)
  rendered_yaml = generator.render_workflow(live_config)
  assert "\n  push:\n" not in rendered_yaml
  assert "runs-on: ${{ matrix." not in rendered_yaml
  assert rendered_yaml.count("\n    strategy:\n") == 1
  assert "name: 🧬 s0-mutants / 🐧 ubuntu (${{ matrix.shard }})\n" in rendered_yaml
  expected_shard_matrix = (
    "    strategy:\n"
    "      fail-fast: false\n"
    "      matrix:\n"
    "        shard:\n"
    "          - 0/4\n"
    "          - 1/4\n"
    "          - 2/4\n"
    "          - 3/4\n"
  )
  assert expected_shard_matrix in rendered_yaml
  assert "      CARGO_MUTANTS_SHARD: ${{ matrix.shard }}\n" in rendered_yaml
  assert "actions/upload-artifact" not in rendered_yaml
  assert "actions/download-artifact" not in rendered_yaml
  assert "fetch-depth: ${{ github.event_name != 'pull_request' && 1 || 0 }}" in rendered_yaml
  assert "defaults:\n  run:\n    shell: bash\n" in rendered_yaml
  assert "  ci-gate:\n" in rendered_yaml
  assert "\n    if: always()\n    steps:\n      - name: 🛒 Checkout repo\n" in rendered_yaml
  assert "uses: $/.github/actions/setup-tarski\n" in rendered_yaml
  assert "TARSKI_BIN: tools/tarski/target/debug/tarski.exe\n" in rendered_yaml
  for expected_lane in (
    "s0-tarski",
    "s0-tarski-windows",
    "s0-tarski-macos",
    "tarski",
    "node",
    "vsix-windows",
    "python",
    "pytest",
    "pytest-windows",
    "rust",
    "rust-windows",
    "rust-macos",
    "bundle",
    "deep-browser",
    "miri",
    "mutants",
    "s0-mutants",
  ):
    assert f"\n  {expected_lane}:\n" in rendered_yaml
  for absent_lane in (
    "s0-tarski-cross-windows",
    "s0-tarski-cross-macos",
    "deep-browser-windows",
    "deep-browser-macos",
    "miri-windows",
    "miri-macos",
    "mutants-windows",
    "mutants-macos",
    "s0-mutants-windows",
    "s0-mutants-macos",
  ):
    assert f"\n  {absent_lane}:\n" not in rendered_yaml
  win_tarski_output = "lane-s0-tarski-windows: ${{ steps.detect.outputs.lane-s0-tarski-windows }}\n"
  assert win_tarski_output in rendered_yaml
  win_tarski_if = "needs.determine-which-jobs.outputs.lane-s0-tarski-windows == 'true'"
  assert win_tarski_if in rendered_yaml
  assert rendered_yaml.count("timeout-minutes:") == len(legs) + 2
  assert "CI_DISPATCH_SCOPE" not in rendered_yaml
  assert "  workflow_dispatch:\n" in rendered_yaml


@pytest.mark.live_repo
def test_check_or_write_workflow_env_fetch_depth_and_cli_exit_codes(tmp_path: Path) -> None:
  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
  (tmp_path / ".github" / "ci.toml").write_text("", encoding="utf-8")
  (tmp_path / "package.json").write_text("{}\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  workflow_path = tmp_path / ".github" / "workflows" / "ci.yaml"
  config_path = tmp_path / ".github" / "ci.toml"
  config_path.write_text(
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-thresholds"
emoji = "📏"
toolchains = ["node"]
fetch_depth = 0
env = { CUSTOM_FLAG = "1" }
paths = ["@node"]
step_name = "Check thresholds"
run = ["npx knip"]

[[lanes]]
id = "static-node"
emoji = "🐸"
runners = ["ubuntu"]
env = { LANE_FLAG = "2" }
checks = ["check-thresholds"]
""",
    encoding="utf-8",
  )

  assert "does not exist" in (
    generator.check_or_write_workflow(True, config_path, workflow_path, tmp_path) or ""
  )
  assert generator.check_or_write_workflow(False, config_path, workflow_path, tmp_path) is None
  assert generator.check_or_write_workflow(True, config_path, workflow_path, tmp_path) is None

  workflow_text = workflow_path.read_text(encoding="utf-8")
  assert '    env:\n      LANE_FLAG: "2"\n' in workflow_text
  assert '        env:\n          CUSTOM_FLAG: "1"\n' in workflow_text
  assert (
    "        with:\n          fetch-depth: 0\n          persist-credentials: false\n"
    in workflow_text
  )

  assert generator.run_cli(["--invalid"], error_stream=io.StringIO()) == 2
  assert generator.run_cli(["--check"], out_stream=io.StringIO()) == 0

  dumped = generator.dump_yaml(
    {
      "colon": "Check lint: oxlint",
      "persist": False,
      "uses": generator.CommentedScalar("actions/checkout@" + ("a" * 40), "v7.0.1"),
      "items": ["s0-tarski", {"name": "Run"}],
    }
  )
  assert 'colon: "Check lint: oxlint"' in dumped
  assert "persist: false" in dumped
  assert f"uses: actions/checkout@{'a' * 40} # v7.0.1" in dumped
  assert "  - s0-tarski" in dumped
  assert "  - name: Run" in dumped


def test_lane_summary_bash_escaping_and_positive_fetch_depth(
  tmp_path: Path,
) -> None:
  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
  (tmp_path / ".github" / "ci.toml").write_text("", encoding="utf-8")
  (tmp_path / "package.json").write_text("{}\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  parsed = config.parse_config(
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-a"
emoji = "🅰️"
toolchains = ["node"]
fetch_depth = 2
paths = ["@node"]
step_name = "Check A"
run = ["echo a"]

[[jobs]]
id = "check-b"
emoji = "🅱️"
toolchains = ["node"]
fetch_depth = 5
paths = ["@node"]
step_name = "Check B"
run = ["echo b"]

[[lanes]]
id = "env"
emoji = "🧪"
runners = ["ubuntu"]
checks = ["check-a", "check-b"]
""",
    repo_root=tmp_path,
    project_toml="",
  )
  rendered = generator.render_workflow(parsed)
  assert "fetch-depth: 5\n" in rendered

  summary_block = rendered.split("name: 📋 Summarize lane checks\n", 1)[1]
  summary_lines: list[str] = []
  for line in summary_block.split("run: |\n", 1)[1].splitlines():
    if line and not line.startswith("          "):
      break
    summary_lines.append(line.removeprefix("          "))
  script = "\n".join(summary_lines) + "\n"
  bash_bin = _find_bash_binary()
  assert bash_bin is not None
  summary_file = tmp_path / "step_summary.md"
  result = subprocess.run(
    [bash_bin, "-c", script],
    env={
      **os.environ,
      "GITHUB_STEP_SUMMARY": str(summary_file),
      "OUTCOME_CHECK_A": "success",
      "OUTCOME_CHECK_B": "failure",
    },
    check=False,
    capture_output=True,
    text=True,
  )
  assert result.returncode == 0, result.stderr
  assert result.stderr == ""
  written = summary_file.read_text(encoding="utf-8")
  assert "### 🧪 `env` / ubuntu\n" in written
  assert "| 🅰️ `check-a` | ✅ Passed |" in written
  assert "| 🅱️ `check-b` | ❌ Failed |" in written


@pytest.mark.live_repo
def test_lane_soft_needs_per_lane_summaries_and_caching_wiring() -> None:
  live_config = config.load_config()
  rendered_yaml = generator.render_workflow(live_config)

  s0_block = _extract_job_block(rendered_yaml, "s0-tarski")
  assert "id: check-tarski\n" in s0_block
  assert "id: save-tarski\n" in s0_block
  assert "id: setup-tarski\n" not in s0_block
  assert "fetch-depth: 0" not in s0_block
  assert "mode: save" in s0_block
  assert "📋 Summarize lane checks" not in s0_block

  tarski_block = _extract_job_block(rendered_yaml, "tarski")
  assert "      - s0-tarski\n" in tarski_block
  assert "fetch-depth: 0\n" in tarski_block
  assert "id: setup-tarski\n" in tarski_block
  assert "steps.setup-tarski.outcome == 'success'" in tarski_block
  assert "📋 Summarize lane checks" in tarski_block

  for multi_lane in (
    "tarski",
    "node",
    "python",
    "rust",
    "rust-windows",
  ):
    assert "📋 Summarize lane checks" in _extract_job_block(rendered_yaml, multi_lane)
  for single_lane in (
    "s0-tarski",
    "s0-tarski-windows",
    "miri",
    "deep-native",
    "deep-wasm",
    "deep-browser",
    "bundle",
    "mutants",
  ):
    assert "📋 Summarize lane checks" not in _extract_job_block(rendered_yaml, single_lane)

  no_tarski_lanes = (
    "s0-tarski",
    "s0-tarski-windows",
    "node",
    "python",
    "rust",
    "rust-windows",
    "bundle-windows",
    "deep-browser",
    "miri",
  )
  for no_tarski_lane in no_tarski_lanes:
    block = _extract_job_block(rendered_yaml, no_tarski_lane)
    assert "needs: determine-which-jobs\n" in block
    assert "id: setup-tarski\n" not in block

  assert "name: 🦀 rust / 🖼️ windows\n" in _extract_job_block(rendered_yaml, "rust-windows")
  assert "name: 🧫 pytest / 🖼️ windows\n" in _extract_job_block(rendered_yaml, "pytest-windows")
  assert "name: 🧩 vsix / 🖼️ windows\n" in _extract_job_block(rendered_yaml, "vsix-windows")

  for win_tarski_consumer in ("deep-native-windows", "pytest-windows"):
    block = _extract_job_block(rendered_yaml, win_tarski_consumer)
    assert "      - s0-tarski-windows\n" in block
    assert "needs.determine-which-jobs.outputs.check-tarski != 'true'" in block
    assert "s0-tarski-macos" not in block

  for ubuntu_tarski_consumer in ("tarski", "pytest", "deep-native", "deep-wasm"):
    block = _extract_job_block(rendered_yaml, ubuntu_tarski_consumer)
    assert "      - s0-tarski\n" in block
    assert "needs.determine-which-jobs.outputs.check-tarski != 'true'" in block

  miri_block = _extract_job_block(rendered_yaml, "miri")
  assert "MIRI_SYSROOT: ${{ github.workspace }}/.cache/miri-sysroot" in miri_block
  assert "miri-sysroot-${{ runner.os }}-${{ runner.arch }}-${{ env.RUST_NIGHTLY_TOOLCHAIN }}" in (
    miri_block
  )
  assert f"cargo +{live_config.env['RUST_NIGHTLY_TOOLCHAIN']} miri setup\n" in miri_block

  wasm_block = _extract_job_block(rendered_yaml, "deep-wasm")
  assert ".cache/wasm-threaded\n            .cache/wasm-single" in wasm_block
  assert wasm_block.index("setup-rust-wasm") < wasm_block.index("setup-rust-wasm-audit")

  e2e_block = _extract_job_block(rendered_yaml, "deep-browser")
  assert "name: 🔭 deep-browser / 🐧 ubuntu\n" in e2e_block
  assert "PLAYWRIGHT_BROWSERS_PATH: ${{ github.workspace }}/.cache/ms-playwright" in e2e_block
  assert "uses: $/.github/actions/setup-playwright\n" in e2e_block
  assert 'install-deps: "true"\n' in e2e_block
  assert ".cache/wasm-threaded\n            .cache/wasm-single" in e2e_block
  assert e2e_block.index("setup-rust-wasm") < e2e_block.index("setup-rust\n")


def test_check_or_write_workflow_audits_repo_workflow_permissions(tmp_path: Path) -> None:
  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
  (tmp_path / ".github" / "ci.toml").write_text("", encoding="utf-8")
  (tmp_path / "package.json").write_text("{}\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  config_path = tmp_path / ".github" / "ci.toml"
  workflow_path = tmp_path / ".github" / "workflows" / "ci.yaml"
  config_path.write_text(
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "lint"
emoji = "✨"
toolchains = ["node"]
paths = ["@node"]
step_name = "Lint"
run = ["echo ok"]

[[lanes]]
id = "static-node"
emoji = "🐸"
runners = ["ubuntu"]
checks = ["lint"]
""",
    encoding="utf-8",
  )
  assert generator.check_or_write_workflow(False, config_path, workflow_path, tmp_path) is None
  (tmp_path / ".github" / "workflows" / "deploy.yml").write_text(
    "permissions: {}\njobs:\n  d:\n    permissions: write-all\n    steps:\n      - run: echo\n",
    encoding="utf-8",
  )
  error = generator.check_or_write_workflow(True, config_path, workflow_path, tmp_path)
  assert error is not None
  assert "deploy.yml" in error
  assert "write-all" in error


def test_render_and_sync_cache_warm_workflow_detects_drift(tmp_path: Path) -> None:
  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
  (tmp_path / "package.json").write_text("{}\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  config_path = tmp_path / ".github" / "ci.toml"
  workflow_path = tmp_path / ".github" / "workflows" / "ci.yaml"
  warm_path = tmp_path / ".github" / "workflows" / "cache-warm.yaml"
  config_path.write_text(
    MINIMAL_TOML_HEADER
    + """
[toolchains.cache-demo]
name = "Cache Demo"
uses = "actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9"
comment = "v6.1.0"

[toolchains.cache-demo.with]
path = ".cache/demo"
key = "demo-${{ env.NODE_VERSION }}-${{ hashFiles('package.json') }}"

[[jobs]]
id = "lint"
emoji = "✨"
toolchains = ["node", "cache-demo"]
paths = ["@node"]
step_name = "Lint"
run = ["echo ok"]

[[lanes]]
id = "static-node"
emoji = "🐸"
runners = ["ubuntu"]
checks = ["lint"]

[cache_warm]
name = "Cache Warm"
branches = ["main"]
env = ["NODE_VERSION"]
paths = ["package.json"]

[[cache_warm.jobs]]
id = "warm-demo"
emoji = "🌙"
runners = ["ubuntu"]

[[cache_warm.jobs.caches]]
id = "demo-cache"
toolchain = "cache-demo"
setup_toolchains = ["node"]
step_name = "Warm demo"
run = ["echo warming"]
""",
    encoding="utf-8",
  )
  assert (
    generator.check_or_write_workflow(False, config_path, workflow_path, tmp_path, warm_path)
    is None
  )
  assert warm_path.is_file()
  warm_text = warm_path.read_text(encoding="utf-8")
  assert "id: demo-cache\n" in warm_text
  assert "if: steps.demo-cache.outputs.cache-hit != 'true'\n" in warm_text
  assert (
    generator.check_or_write_workflow(True, config_path, workflow_path, tmp_path, warm_path) is None
  )

  warm_path.write_text("# drifted\n", encoding="utf-8")
  drift = generator.check_or_write_workflow(True, config_path, workflow_path, tmp_path, warm_path)
  assert drift is not None
  assert "out of date" in drift


def test_render_workflow_rejects_tarski_consumer_without_rust_stable_toolchain(
  tmp_path: Path,
) -> None:
  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
  (tmp_path / ".github" / "ci.toml").write_text("", encoding="utf-8")
  (tmp_path / "package.json").write_text("{}\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  parsed = config.parse_config(
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-s0"
emoji = "🏛️"
toolchains = ["node"]
produces_tool = "tarski"
paths = ["@node"]
step_name = "S0"
run = ["echo s0"]

[[jobs]]
id = "check-consumer"
emoji = "📏"
tool_deps = ["tarski"]
paths = ["@node"]
step_name = "Consumer"
run = ["echo consumer"]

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
""",
    repo_root=tmp_path,
    project_toml="",
  )
  with pytest.raises(ValueError, match=r"RUST_STABLE_TOOLCHAIN"):
    generator.render_workflow(parsed)


@settings(max_examples=40)
@given(
  hazard=st.one_of(
    st.sampled_from(["", "true", "FALSE", "null", "yes", "No", "0", "-42", "3.14", "~"]),
    st.text(min_size=1, max_size=20).map(lambda s: f" {s}"),
    st.text(min_size=1, max_size=20).map(lambda s: f"{s}: trailing"),
    st.text(min_size=1, max_size=20).map(lambda s: f"!{s}"),
  )
)
def test_format_scalar_quotes_yaml_plain_scalar_hazards(hazard: str) -> None:
  [rendered_line] = generator.dump_yaml({"v": hazard})
  formatted = rendered_line.removeprefix("v: ")
  assert formatted.startswith('"')
  assert formatted.endswith('"')
  assert json.loads(formatted) == hazard
