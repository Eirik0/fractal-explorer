"""Unit and property tests for tools.ci.generator, per-OS unrolling, and justfile parity."""

import io
import json
import os
import subprocess
from pathlib import Path
from typing import cast

from hypothesis import given, settings, strategies as st

from tools.ci import config, decoders, generator


COMPOSITE_JOB_TARGETS: dict[str, tuple[str, ...]] = {
  "build-release": ("build-ui", "check-embed", "build-server-release"),
}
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
REPO_LINT_CARGO_RUN_PREFIX = "cargo run --locked --manifest-path tools/repo_lint/Cargo.toml -- "
REPO_LINT_PREBUILT_CMD_PREFIX = "./tools/repo_lint/target/debug/repo_lint "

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


def test_render_workflow_invariants_unrolling_and_cli_exit_codes(tmp_path: Path) -> None:
  live_cfg = config.load_config()
  legs = config.expand_job_legs(live_cfg)
  rendered_yaml = generator.render_workflow(live_cfg)
  assert "\n  push:\n" not in rendered_yaml
  assert "\n    strategy:\n" not in rendered_yaml
  assert "fetch-depth: ${{ github.event_name != 'pull_request' && 1 || 0 }}" in rendered_yaml
  assert "defaults:\n  run:\n    shell: bash\n" in rendered_yaml
  assert "  ci-gate:\n" in rendered_yaml
  assert "\n    if: always()\n    steps:\n      - name: 🛒 Checkout repo\n" in rendered_yaml
  assert "uses: $/.github/actions/setup-repo-lint\n" in rendered_yaml
  assert "REPO_LINT_BIN: tools/repo_lint/target/debug/repo_lint.exe\n" in rendered_yaml
  assert "name: repo-lint-windows-latest\n" in rendered_yaml
  assert "\n  check-s0-windows:\n" in rendered_yaml
  assert "\n  check-s0-macos:\n" in rendered_yaml
  assert rendered_yaml.count("timeout-minutes:") == len(legs) + 2
  assert "CI_DISPATCH_SCOPE: ${{ github.event.inputs.scope }}" in rendered_yaml
  assert "CI_BASE_REF: ${{ github.event.inputs.base_ref }}" in rendered_yaml
  assert "      - all\n          - check-mutants\n" in rendered_yaml

  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
  (tmp_path / "package.json").write_text("{}\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  wf_path = tmp_path / ".github" / "workflows" / "ci.yaml"
  cfg_path = tmp_path / ".github" / "ci.toml"
  cfg_path.write_text(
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
    generator.check_or_write_workflow(True, cfg_path, wf_path, tmp_path) or ""
  )
  assert generator.check_or_write_workflow(False, cfg_path, wf_path, tmp_path) is None
  assert generator.check_or_write_workflow(True, cfg_path, wf_path, tmp_path) is None

  wf_text = wf_path.read_text(encoding="utf-8")
  assert '    env:\n      CUSTOM_FLAG: "1"\n' in wf_text
  assert (
    "        with:\n          fetch-depth: 0\n          persist-credentials: false\n" in wf_text
  )

  assert generator.run_cli(["--invalid"], err_stream=io.StringIO()) == 2
  assert generator.run_cli(["--check"], out_stream=io.StringIO()) == 0

  dumped = generator.dump_yaml(
    {
      "colon": "Check lint: oxlint",
      "persist": False,
      "uses": generator.CommentedScalar("actions/checkout@" + ("a" * 40), "v7.0.1"),
      "items": ["check-s0", {"name": "Run"}],
    }
  )
  assert 'colon: "Check lint: oxlint"' in dumped
  assert "persist: false" in dumped
  assert f"uses: actions/checkout@{'a' * 40} # v7.0.1" in dumped
  assert "  - check-s0" in dumped
  assert "  - name: Run" in dumped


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
    raw_attrs = cast("list[object]", entry["attributes"])
    recipe_env: dict[str, str] = {}
    for attr in raw_attrs:
      if isinstance(attr, dict) and "env" in attr:
        pair = cast("list[str]", cast("dict[str, object]", attr)["env"])
        recipe_env[pair[0]] = pair[1]
    envs[name] = recipe_env
  return commands, deps, envs


def _normalize_just_cmd_for_ci(recipe_name: str, cmd: str, job: config.JobSpec) -> str:
  normalized = cmd.replace(" --offline ", " ") if recipe_name == "check-deny" else cmd
  if "repo-lint" in job.tool_deps and normalized.startswith(REPO_LINT_CARGO_RUN_PREFIX):
    return f"{REPO_LINT_PREBUILT_CMD_PREFIX}{normalized.removeprefix(REPO_LINT_CARGO_RUN_PREFIX)}"
  return normalized


def _non_comment_ignore_lines(path: Path) -> list[str]:
  return [
    line.strip()
    for line in path.read_text(encoding="utf-8").splitlines()
    if line.strip() and not line.strip().startswith("#")
  ]


def _is_nightly_pin(pin: str) -> bool:
  if not pin.startswith("nightly-"):
    return False
  parts = pin.removeprefix("nightly-").split("-")
  return [len(part) for part in parts] == [4, 2, 2] and all(
    part.isascii() and part.isdigit() for part in parts
  )


def _is_cargo_locked_target_cmd(cmd: str) -> bool:
  tokens = cmd.split()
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


def test_live_ci_config_workflow_sync_and_justfile_command_parity() -> None:
  live_cfg = config.load_config()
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
  assert alias_targets == {"run": "run-server-release", "run-dev": "run-server-dev"}
  assert recipes["run-server-release"][0].startswith("cargo run --locked --release ")
  assert recipes["run-server-release"][0].endswith(" -- {{args}}")
  assert recipes["run-server-dev"] == ("uv run --locked python -m tools.launcher.dev {{args}}",)
  assert "check-s0-fast" in deps["check-fast"]
  assert "check-lint-ts-fast" in deps["check-fast"]
  assert "check-lint-rust-fast" in deps["check-fast"]
  assert all("cargo doc " not in cmd for cmd in recipes["check-s0-fast"])
  assert recipes["check-lint-ts-fast"] == ("npx oxlint .",)
  assert recipes["check-lint-rust-fast"] == (recipes["check-lint-rust"][0],)
  assert recipes["install"][0] == "npm ci"
  assert deps["fix"] == ("fix-contracts", "fix-ci", "fix-lint", "fix-format")
  check_deps = deps["check"]
  assert check_deps.index("check-tests") < check_deps.index("check-deny")
  assert check_deps.index("check-embed") < check_deps.index("check-deny")

  for recipe_name, cmds in recipes.items():
    for cmd in cmds:
      assert cmd.split(" ", 1)[0] in ALLOWED_JUST_BINARIES, (
        f"Non-binary command in '{recipe_name}': {cmd}"
      )
      for bad in FORBIDDEN_SHELL_SNIPPETS:
        assert bad not in cmd, f"Forbidden shell construct '{bad}' in '{recipe_name}': {cmd}"
      assert "'*" not in cmd, f"Single-quoted glob in '{recipe_name}': {cmd}"

  for job in live_cfg.jobs:
    targets = COMPOSITE_JOB_TARGETS.get(job.id, (job.id,))
    expected_run = tuple(
      _normalize_just_cmd_for_ci(target, cmd, job) for target in targets for cmd in recipes[target]
    )
    assert job.run == expected_run, f"justfile command drift for CI job '{job.id}'"
    merged_env = {k: v for target in targets for k, v in recipe_envs[target].items()}
    assert job.env == merged_env, f"justfile [env(...)] drift for CI job '{job.id}'"


def test_ignore_sync_and_nightly_pin_and_locked_flags() -> None:
  assert _non_comment_ignore_lines(
    config.REPO_ROOT / ".htmlvalidateignore"
  ) == _non_comment_ignore_lines(config.REPO_ROOT / ".gitignore")

  live_cfg = config.load_config()
  ci_nightly = live_cfg.env["RUST_NIGHTLY_TOOLCHAIN"]
  assert _is_nightly_pin(ci_nightly)

  vscode_settings = decoders.load_jsonc_object(
    (config.REPO_ROOT / ".vscode" / "settings.json").read_text(encoding="utf-8")
  )
  assert vscode_settings["rust-analyzer.rustfmt.extraArgs"] == [f"+{ci_nightly}"]

  recipes, _, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
  assert recipes["check-format-rust"][0].startswith(f"cargo +{ci_nightly} fmt ")
  locked_recipe_cmds = [
    cmd for cmds in recipes.values() for cmd in cmds if _is_cargo_locked_target_cmd(cmd)
  ]
  assert all("--locked" in cmd for cmd in locked_recipe_cmds)

  locked_ci_cmds = [
    cmd for job in live_cfg.jobs for cmd in job.run if _is_cargo_locked_target_cmd(cmd)
  ]
  assert all("--locked" in cmd for cmd in locked_ci_cmds)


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
