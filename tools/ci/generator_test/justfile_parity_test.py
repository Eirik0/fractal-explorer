"""Live-repository `justfile` command parity, `setup-rust` cache inputs, and nightly pin tests."""

import os
import subprocess
from pathlib import Path
from typing import cast

import pytest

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
    just_settings = cast("dict[str, object]", dump["settings"])
    assert just_settings["shell"] == {"command": "cmd.exe", "arguments": ["/d", "/c"]}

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
def test_ui_build_recipes_typecheck_ui_without_vscode_extension() -> None:
  recipes, deps, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
  assert any(
    "tools/vscode-tarski/tsconfig.json" in command for command in recipes["check-types-ts"]
  )
  for ui_build in ("build-page-release", "build-ui-server"):
    assert "check-types-ts" not in deps[ui_build]
    ui_typecheck_commands = [
      command for dep in deps[ui_build] for command in recipes[dep] if "tsc -b" in command
    ]
    assert ui_typecheck_commands, f"Expected UI-only tsc -b dependency on '{ui_build}'"
    assert all("tools/vscode-tarski/" not in command for command in ui_typecheck_commands)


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
    "toolchain": "${{ env.RUST_STABLE_TOOLCHAIN }}",
    "components": "clippy",
    "targets": "wasm32-unknown-unknown",
    "cache-shared-key": "tarski-debug",
    "cache-workspaces": "tools/tarski -> target",
  }
  assert "cache-workspaces" not in rust_with_by_job["check-lint-rust"]
  assert rust_with_by_job["check-lint-rust"] == {
    "toolchain": "${{ env.RUST_STABLE_TOOLCHAIN }}",
    "components": "clippy",
    "targets": "wasm32-unknown-unknown",
  }
  assert rust_with_by_job["check-mutants"] == {
    "toolchain": "${{ env.RUST_STABLE_TOOLCHAIN }}",
    "components": "clippy",
    "targets": "wasm32-unknown-unknown",
    "cache": "false",
  }
  assert rust_with_by_job["check-mutants-tarski"] == {
    "toolchain": "${{ env.RUST_STABLE_TOOLCHAIN }}",
    "components": "clippy",
    "targets": "wasm32-unknown-unknown",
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
