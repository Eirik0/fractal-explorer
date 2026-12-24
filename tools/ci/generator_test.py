"""Unit and property tests for tools.ci.generator, per-OS unrolling, and justfile parity."""

import io
import json
import os
import subprocess
from pathlib import Path
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci import config, decoders, generator


COMPOSITE_JOB_TARGETS: dict[str, tuple[str, ...]] = {
  "build-release": ("build-ui-server", "build-ui", "check-embed", "build-server-release"),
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


@pytest.mark.live_repo
def test_render_workflow_invariants_unrolling_and_cli_exit_codes(tmp_path: Path) -> None:
  live_config = config.load_config()
  legs = config.expand_job_legs(live_config)
  rendered_yaml = generator.render_workflow(live_config)
  assert "\n  push:\n" not in rendered_yaml
  assert "\n    strategy:\n" not in rendered_yaml
  assert "fetch-depth: ${{ github.event_name != 'pull_request' && 1 || 0 }}" in rendered_yaml
  assert "defaults:\n  run:\n    shell: bash\n" in rendered_yaml
  assert "  ci-gate:\n" in rendered_yaml
  assert "\n    if: always()\n    steps:\n      - name: 🛒 Checkout repo\n" in rendered_yaml
  assert "uses: $/.github/actions/setup-tarski\n" in rendered_yaml
  assert "TARSKI_BIN: tools/tarski/target/debug/tarski.exe\n" in rendered_yaml
  assert "name: tarski-windows-latest\n" in rendered_yaml
  assert "\n  check-tarski-windows:\n" in rendered_yaml
  assert "\n  check-tarski-macos:\n" in rendered_yaml
  assert "check-tarski-windows: ${{ steps.detect.outputs.check-tarski-windows }}\n" in rendered_yaml
  assert "needs.determine-which-jobs.outputs.check-tarski-windows == 'true'" in rendered_yaml
  assert rendered_yaml.count("timeout-minutes:") == len(legs) + 2
  for mutants_id in ("check-mutants", "check-mutants-tarski"):
    assert f"\n  {mutants_id}:\n" in rendered_yaml
    assert f"\n  {mutants_id}-windows:\n" not in rendered_yaml
    assert f"\n  {mutants_id}-macos:\n" not in rendered_yaml
  assert "CI_DISPATCH_SCOPE" not in rendered_yaml
  assert "  workflow_dispatch:\n" in rendered_yaml

  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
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
""",
    encoding="utf-8",
  )

  assert "does not exist" in (
    generator.check_or_write_workflow(True, config_path, workflow_path, tmp_path) or ""
  )
  assert generator.check_or_write_workflow(False, config_path, workflow_path, tmp_path) is None
  assert generator.check_or_write_workflow(True, config_path, workflow_path, tmp_path) is None

  workflow_text = workflow_path.read_text(encoding="utf-8")
  assert '    env:\n      CUSTOM_FLAG: "1"\n' in workflow_text
  assert "CI_DISPATCH_SCOPE" not in workflow_text
  assert "CI_BASE_REF" not in workflow_text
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
      "items": ["check-tarski", {"name": "Run"}],
    }
  )
  assert 'colon: "Check lint: oxlint"' in dumped
  assert "persist: false" in dumped
  assert f"uses: actions/checkout@{'a' * 40} # v7.0.1" in dumped
  assert "  - check-tarski" in dumped
  assert "  - name: Run" in dumped


@pytest.mark.live_repo
def test_swimlane_affinity_keeps_primary_chained_matrix_legs_off_tarski_windows() -> None:
  live_config = config.load_config()
  rendered_yaml = generator.render_workflow(live_config)
  for non_tarski_win_job in (
    "build-release-windows",
    "check-tests-ui-windows",
    "check-tests-vsix-windows",
  ):
    block = rendered_yaml.split(f"\n  {non_tarski_win_job}:\n", 1)[1].split("\n\n  ", 1)[0]
    assert "      - check-tarski\n" in block
    assert "      - check-tarski-windows\n" not in block
    assert "needs.determine-which-jobs.outputs.check-tarski-windows" not in block
  for tarski_win_job in ("check-tests-python-windows", "check-deep-native-windows"):
    block = rendered_yaml.split(f"\n  {tarski_win_job}:\n", 1)[1].split("\n\n  ", 1)[0]
    assert "      - check-tarski-windows\n" in block
  miri_win_block = rendered_yaml.split("\n  check-miri-windows:\n", 1)[1].split("\n\n  ", 1)[0]
  assert "check-tarski" not in miri_win_block

  transitive_tool_config = config.CiConfig(
    name=live_config.name,
    env=live_config.env,
    always_trigger_paths=live_config.always_trigger_paths,
    matrix_os=live_config.matrix_os,
    targets=live_config.targets,
    jobs=tuple(
      config.JobSpec(
        id=job.id,
        emoji=job.emoji,
        toolchains=job.toolchains,
        needs=("check-types-python",),
        os_matrix=job.os_matrix,
        paths=job.paths,
        step_name=job.step_name,
        run=job.run,
        targets=job.targets,
        filter_globs=job.filter_globs,
        include_artifact_deps=job.include_artifact_deps,
        tool_deps=job.tool_deps,
        produces_tool=job.produces_tool,
        timeout_minutes=job.timeout_minutes,
        fetch_depth=job.fetch_depth,
        tier=job.tier,
        env=job.env,
      )
      if job.id == "check-tests-python"
      else job
      for job in live_config.jobs
    ),
  )
  transitive_yaml = generator.render_workflow(transitive_tool_config)
  py_win_block = transitive_yaml.split("\n  check-tests-python-windows:\n", 1)[1].split(
    "\n\n  ", 1
  )[0]
  assert "      - check-tarski-windows\n" in py_win_block
  assert "needs.check-tarski-windows.result == 'success'" in py_win_block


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


def _normalize_just_command_for_ci(recipe_name: str, command: str, job: config.JobSpec) -> str:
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
  assert rust_with_by_job["check-tarski"].get("cache-shared-key") == "tarski-debug"
  assert rust_with_by_job["check-tarski"].get("cache-workspaces") == "tools/tarski -> target"
  assert "cache-workspaces" not in rust_with_by_job["check-lint-rust"]
  assert rust_with_by_job["check-mutants"].get("cache") == "false"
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
  assert recipes["check-format-rust"][0].startswith(f"cargo +{ci_nightly} fmt ")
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


def test_audit_workflow_permissions_enforces_least_privilege_and_blocks_bypasses(
  tmp_path: Path,
) -> None:
  bad_cases = (
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      contents: read\n"
        "    steps:\n      - uses: actions/configure-pages@deadbeef\n"
      ),
      "configure-pages",
    ),
    (
      (
        "permissions: {}\njobs:\n  d:\n    permissions:\n      pages: write\n"
        "    steps:\n      - uses: actions/deploy-pages@deadbeef\n"
      ),
      "deploy-pages",
    ),
    (
      "permissions: {}\njobs:\n  b:\n    permissions: write-all\n    steps:\n      - run: echo\n",
      "write-all",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions: { contents: write }\n"
        "    steps:\n      - run: echo\n"
      ),
      "non-block permissions",
    ),
    (
      ("permissions:\n  contents: write # sneaky\njobs:\n  b:\n    steps:\n      - run: echo\n"),
      "top-level: unexpected contents: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      contents: write # sneaky\n"
        "    steps:\n      - run: echo\n"
      ),
      "unexpected contents: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      attestations: write\n"
        "    steps:\n      - run: echo\n"
      ),
      "unexpected attestations: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  b:\n    permissions:\n      packages: write\n"
        "    steps:\n      - run: echo\n"
      ),
      "unexpected packages: write",
    ),
    (
      (
        "permissions: {}\njobs:\n  # Section:\n  ok:\n    permissions:\n      contents: read\n"
        "    steps:\n      - run: echo\n  bad: # notify\n    permissions: write-all\n"
        "    steps:\n      - run: echo\n"
      ),
      "bad: disallowed or non-block permissions value 'write-all'",
    ),
  )
  for sample, expected in bad_cases:
    errors = generator.audit_workflow_permissions(sample)
    assert any(expected in error for error in errors), (expected, errors)

  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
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
