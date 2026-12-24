"""Unit and property tests for tools.ci.generator, lane-packed unrolling, and justfile parity."""

import io
import json
import os
import shutil
import subprocess
from pathlib import Path
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci import config, decoders, generator, schema


COMPOSITE_JOB_TARGETS: dict[str, tuple[str, ...]] = {
  "check-bundle": ("build-ui-server", "build-ui", "check-embed", "build-server-release"),
}
CI_ONLY_JOB_ENV_KEYS = frozenset({"CARGO_MUTANTS_JOBS"})
ALLOWED_JUST_BINARIES = frozenset({"cargo", "cargo-deny", "just", "node", "npm", "npx", "uv"})
FORBIDDEN_SHELL_SNIPPETS = (
  "&&",
  "||",
  ";",
  "|",
  ">",
  "<",
  "$(",
  "`",
  "target/release/",
  "target\\release\\",
)
LOCKED_CARGO_SUBCOMMANDS = frozenset({"build", "clippy", "doc", "fetch", "install", "run", "test"})
LOCKED_CARGO_COMPOUND_SUBCOMMANDS = frozenset({("miri", "test"), ("nextest", "run")})
TARSKI_CARGO_RUN_PREFIX = "cargo run --locked --manifest-path tools/tarski/Cargo.toml -- "
TARSKI_PREBUILT_COMMAND_PREFIX = "./tools/tarski/target/debug/tarski "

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


@pytest.mark.live_repo
def test_render_workflow_lane_packing_invariants() -> None:
  live_config = config.load_config()
  legs = schema.expand_lane_legs(live_config)
  rendered_yaml = generator.render_workflow(live_config)
  assert "\n  push:\n" not in rendered_yaml
  assert "\n    strategy:\n" not in rendered_yaml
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
    "miri",
    "mutants",
    "s0-mutants",
  ):
    assert f"\n  {expected_lane}:\n" in rendered_yaml
  for absent_lane in (
    "s0-tarski-cross-windows",
    "s0-tarski-cross-macos",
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
  assert "target/wasm-threaded\n            target/wasm-single" in wasm_block
  assert wasm_block.index("setup-rust-wasm") < wasm_block.index("setup-rust-wasm-audit")


def _dump_justfile(justfile_path: Path) -> dict[str, object]:
  raw = subprocess.check_output(
    ["just", "--justfile", str(justfile_path), "--dump", "--dump-format", "json"],
    text=True,
    encoding="utf-8",
  )
  return decoders.load_json_object(raw)


def _render_just_body_fragment(part: object) -> str:
  if isinstance(part, str):
    return part
  if isinstance(part, list):
    items = cast("list[object]", part)
    if len(items) == 1 and isinstance(items[0], list):
      pair = cast("list[object]", items[0])
      if len(pair) == 2 and pair[0] == "variable":
        return f"{{{{{pair[1]}}}}}"
    return str(items)
  return str(part)


def _extract_just_recipes(
  dump: dict[str, object],
) -> tuple[dict[str, tuple[str, ...]], dict[str, tuple[str, ...]], dict[str, dict[str, str]]]:
  raw_recipes = cast("dict[str, dict[str, object]]", dump["recipes"])
  commands: dict[str, tuple[str, ...]] = {}
  deps: dict[str, tuple[str, ...]] = {}
  envs: dict[str, dict[str, str]] = {}
  for name, entry in raw_recipes.items():
    body = cast("list[list[object]]", entry["body"])
    lines = [
      rendered
      for parts in body
      if (rendered := "".join(_render_just_body_fragment(p) for p in parts).strip())
    ]
    commands[name] = tuple(lines)
    raw_deps = cast("list[dict[str, object]]", entry["dependencies"])
    deps[name] = tuple(str(dep["recipe"]) for dep in raw_deps)
    raw_attributes = cast("list[object]", entry["attributes"])
    recipe_env: dict[str, str] = {}
    for attribute in raw_attributes:
      if isinstance(attribute, dict) and "env" in attribute:
        pair = cast("list[str]", cast("dict[str, object]", attribute)["env"])
        recipe_env[pair[0]] = pair[1]
    envs[name] = recipe_env
  return commands, deps, envs


def _normalize_just_command_for_ci(recipe_name: str, command: str, job: schema.JobSpec) -> str:
  normalized = command.replace(" --offline ", " ") if recipe_name == "check-deny" else command
  if (
    recipe_name == "check-mutants" and normalized == "uv run --locked python -m tools.tasks.mutants"
  ):
    return f"{normalized} --manifest-path Cargo.toml"
  if (
    recipe_name == "check-mutants-tarski"
    and normalized
    == "uv run --locked python -m tools.tasks.mutants --manifest-path tools/tarski/Cargo.toml"
  ):
    return f"{normalized} --in-place"
  if "tarski" in job.tool_deps and normalized.startswith(TARSKI_CARGO_RUN_PREFIX):
    return f"{TARSKI_PREBUILT_COMMAND_PREFIX}{normalized.removeprefix(TARSKI_CARGO_RUN_PREFIX)}"
  return normalized


def _is_nightly_pin(pin: str) -> bool:
  if not pin.startswith("nightly-"):
    return False
  parts = pin.removeprefix("nightly-").split("-")
  return [len(part) for part in parts] == [4, 2, 2] and all(
    part.isascii() and part.isdigit() for part in parts
  )


def _is_cargo_locked_target_command(command: str) -> bool:
  tokens = command.split()
  if not tokens:
    return False
  if tokens[0] == "cargo-deny":
    return "check" in tokens[1:]
  if tokens[0] != "cargo":
    return False
  rest = tokens[2:] if len(tokens) > 1 and tokens[1].startswith("+") else tokens[1:]
  return bool(rest) and (
    rest[0] in LOCKED_CARGO_SUBCOMMANDS or tuple(rest[:2]) in LOCKED_CARGO_COMPOUND_SUBCOMMANDS
  )


@pytest.mark.live_repo
def test_live_ci_config_workflow_sync_and_justfile_command_parity() -> None:
  live_config = config.load_config()
  assert generator.check_or_write_workflow(check_only=True) is None
  assert not (config.REPO_ROOT / "Makefile").exists()
  assert not (config.REPO_ROOT / "requirements-dev.txt").exists()
  assert not (config.REPO_ROOT / "pyrightconfig.json").exists()
  assert not (config.REPO_ROOT / ".agents" / "pyrightconfig.json").exists()

  justfile_path = config.REPO_ROOT / "justfile"
  justfile_text = justfile_path.read_text(encoding="utf-8")
  assert '[windows]\nset shell := ["cmd.exe", "/d", "/c"]\n' in justfile_text
  assert "install-node" not in justfile_text

  dump = _dump_justfile(justfile_path)
  if os.name == "nt":
    settings = cast("dict[str, object]", dump["settings"])
    assert settings["shell"] == {"command": "cmd.exe", "arguments": ["/d", "/c"]}

  recipes, deps, recipe_envs = _extract_just_recipes(dump)
  raw_aliases = cast("dict[str, dict[str, object]]", dump["aliases"])
  alias_targets = {name: str(entry["target"]) for name, entry in raw_aliases.items()}
  assert alias_targets == {
    "page": "run-page-release",
    "page-dev": "run-page-dev",
    "run": "run-server-release",
    "run-dev": "run-server-dev",
  }
  assert recipes["run-server-release"][0].startswith("cargo run --locked --release ")
  assert recipes["run-server-release"][0].endswith(" -- {{args}}")
  assert recipes["run-server-dev"] == ("uv run --locked python -m tools.launcher.dev {{args}}",)
  assert "check-fast" not in recipes
  assert all(not name.endswith("-fast") for name in recipes)
  assert deps["clean-all"] == ("clean",)
  assert recipes["install"][0] == "npm ci"
  assert recipes["check"] == (
    "uv run --no-project --python 3.15 python -S -m tools.tasks.check check {{args}}",
  )
  assert recipes["check-deep"] == (
    "uv run --no-project --python 3.15 python -S -m tools.tasks.check deep {{args}}",
  )
  assert recipes["fix"] == (
    "uv run --no-project --python 3.15 python -S -m tools.tasks.check fix {{args}}",
  )
  assert recipes["fix-lint-rust"] == (
    "uv run --no-project --python 3.15 python -S -m tools.tasks.check fix-lint-rust {{args}}",
  )

  for recipe_name, commands in recipes.items():
    for command in commands:
      assert command.split(" ", 1)[0] in ALLOWED_JUST_BINARIES, (
        f"Non-binary command in '{recipe_name}': {command}"
      )
      for bad in FORBIDDEN_SHELL_SNIPPETS:
        assert bad not in command, (
          f"Forbidden shell construct '{bad}' in '{recipe_name}': {command}"
        )
      assert "'*" not in command, f"Single-quoted glob in '{recipe_name}': {command}"

  for job in live_config.jobs:
    targets = COMPOSITE_JOB_TARGETS.get(job.id, (job.id,))
    expected_run = tuple(
      _normalize_just_command_for_ci(target, command, job)
      for target in targets
      for command in recipes[target]
    )
    assert job.run == expected_run, f"justfile command drift for CI job '{job.id}'"
    merged_env = {k: v for target in targets for k, v in recipe_envs[target].items()}
    ci_env = {k: v for k, v in job.env.items() if k not in CI_ONLY_JOB_ENV_KEYS}
    assert ci_env == merged_env, f"justfile [env(...)] drift for CI job '{job.id}'"
  assert next(job for job in live_config.jobs if job.id == "check-mutants").env == {
    "CARGO_MUTANTS_JOBS": "2"
  }
  assert next(job for job in live_config.jobs if job.id == "check-mutants-tarski").env == {}

  covered_domains: set[str] = set()
  for job in live_config.jobs:
    for command in job.run:
      if "--domain=" in command:
        spec = command.split("--domain=", 1)[1].split()[0]
        covered_domains.update(part.strip() for part in spec.split(",") if part.strip())
  assert covered_domains == {"topology", "proofs", "rust", "ts", "python", "css", "html"}


@pytest.mark.live_repo
def test_mutants_ci_cache_sharing_and_setup_rust_inputs() -> None:
  live_config = config.load_config()
  setup_rust_text = (
    config.REPO_ROOT / ".github" / "actions" / "setup-rust" / "action.yaml"
  ).read_text(encoding="utf-8")
  assert "shared-key: ${{ inputs.cache-shared-key }}" in setup_rust_text
  assert "save-if: ${{ inputs.cache-save }}" in setup_rust_text
  assert "workspaces: ${{ inputs.cache-workspaces }}" in setup_rust_text

  rust_with_by_job = {
    job.id: next(
      toolchain.with_args
      for toolchain in job.toolchains
      if toolchain.uses == "$/.github/actions/setup-rust"
    )
    for job in live_config.jobs
    if job.id in {"check-tarski", "check-lint-rust", "check-mutants", "check-mutants-tarski"}
  }
  assert rust_with_by_job["check-tarski"] == {
    "cache-shared-key": "tarski-debug",
    "cache-workspaces": "tools/tarski -> target",
  }
  assert "cache-workspaces" not in rust_with_by_job["check-lint-rust"]
  assert rust_with_by_job["check-mutants"] == {"cache": "false"}
  assert rust_with_by_job["check-mutants-tarski"] == {
    "cache-shared-key": "tarski-debug",
    "cache-save": "false",
    "cache-workspaces": "tools/tarski -> target",
  }


@pytest.mark.live_repo
def test_nightly_pin_and_locked_flags() -> None:
  live_config = config.load_config()
  ci_nightly = live_config.env["RUST_NIGHTLY_TOOLCHAIN"]
  assert _is_nightly_pin(ci_nightly)

  vscode_settings = decoders.load_jsonc_object(
    (config.REPO_ROOT / ".vscode" / "settings.json").read_text(encoding="utf-8")
  )
  assert vscode_settings["rust-analyzer.rustfmt.extraArgs"] == [f"+{ci_nightly}"]

  recipes, _, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
  expected_nightly_prefix = f"cargo +{ci_nightly} "
  for recipe_name in ("check-format-rust", "fix-format-rust", "check-miri"):
    assert recipes[recipe_name], f"Expected nightly commands in '{recipe_name}'"
    assert all(command.startswith(expected_nightly_prefix) for command in recipes[recipe_name]), (
      f"Nightly pin drift in justfile recipe '{recipe_name}': {recipes[recipe_name]}"
    )
  for recipe_name, commands in recipes.items():
    for command in commands:
      if command.startswith("cargo +nightly-"):
        assert command.startswith(expected_nightly_prefix), (
          f"Nightly pin drift in justfile recipe '{recipe_name}': {command}"
        )
  for job in live_config.jobs:
    for command in job.run:
      if command.startswith("cargo +nightly-"):
        assert command.startswith(expected_nightly_prefix), (
          f"Nightly pin drift in CI job '{job.id}': {command}"
        )
  locked_recipe_commands = [
    command
    for commands in recipes.values()
    for command in commands
    if _is_cargo_locked_target_command(command)
  ]
  assert all("--locked" in command for command in locked_recipe_commands)

  locked_ci_commands = [
    command
    for job in live_config.jobs
    for command in job.run
    if _is_cargo_locked_target_command(command)
  ]
  assert all("--locked" in command for command in locked_ci_commands)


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
