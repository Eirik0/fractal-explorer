"""Unit and property tests for tools.ci.config, justfile parity, and 4-way toolchain semver pins."""

import os
import shlex
import shutil
import subprocess
from pathlib import Path
from typing import cast

import pytest
from hypothesis import given, strategies as st

from tools.ci import agents_md, config, decoders, detect, generator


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
REQUIRED_MISE_PLATFORMS = ("linux-arm64", "linux-x64", "macos-arm64", "windows-x64")
MIN_JUST_VERSION = (1, 57, 0)
SHA1_HEX_LENGTH = 40
HEX_LOWER_CHARS = frozenset("0123456789abcdef")
LOCKED_CARGO_SUBCOMMANDS = frozenset({"build", "clippy", "doc", "fetch", "install", "run", "test"})
LOCKED_CARGO_COMPOUND_SUBCOMMANDS = frozenset({("miri", "test"), ("nextest", "run")})
IGNORED_SCAN_DIRS = frozenset(
  {".git", ".hypothesis", ".pytest_cache", ".venv", "node_modules", "target"}
)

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


def _dump_justfile(justfile_path: Path) -> dict[str, object]:
  raw = subprocess.check_output(
    ["just", "--justfile", str(justfile_path), "--dump", "--dump-format", "json"],
    text=True,
    encoding="utf-8",
  )
  return decoders.load_json_object(raw)


def _extract_just_recipes(
  dump: dict[str, object],
) -> tuple[dict[str, tuple[str, ...]], dict[str, tuple[str, ...]], dict[str, dict[str, str]]]:
  raw_recipes = cast("dict[str, dict[str, object]]", dump["recipes"])
  commands: dict[str, tuple[str, ...]] = {}
  deps: dict[str, tuple[str, ...]] = {}
  envs: dict[str, dict[str, str]] = {}
  for name, entry in raw_recipes.items():
    body = cast("list[list[object]]", entry["body"])
    lines = [rendered for parts in body if (rendered := "".join(str(p) for p in parts).strip())]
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
    key, _, raw_val = line.strip().partition(":")
    env_map[key.strip()] = raw_val.strip().strip('"')
  return env_map


def _non_comment_ignore_lines(path: Path) -> list[str]:
  return [
    line.strip()
    for line in path.read_text(encoding="utf-8").splitlines()
    if line.strip() and not line.strip().startswith("#")
  ]


def _is_exact_semver(version: str) -> bool:
  parts = version.split(".")
  return len(parts) == 3 and all(part.isascii() and part.isdigit() for part in parts)


def _is_exact_py_dep(spec: str) -> bool:
  name, sep, version = spec.partition("==")
  valid_name = bool(name) and all(
    ch.isascii() and (ch.islower() or ch.isdigit() or ch == "-") for ch in name
  )
  return bool(sep) and valid_name and _is_exact_semver(version)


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
    and all(ch in HEX_LOWER_CHARS for ch in sha)
  )


def _consume_json_string(raw: str, start: int) -> tuple[str, int]:
  idx = start + 1
  length = len(raw)
  while idx < length:
    if raw[idx] == "\\":
      idx += 2
      continue
    if raw[idx] == '"':
      return raw[start : idx + 1], idx + 1
    idx += 1
  return raw[start:], length


def _strip_jsonc_comments(raw: str) -> str:
  out: list[str] = []
  idx = 0
  length = len(raw)
  while idx < length:
    if raw[idx] == '"':
      literal, idx = _consume_json_string(raw, idx)
      out.append(literal)
    elif raw.startswith("//", idx):
      stops = [pos for pos in (raw.find("\n", idx + 2), raw.find("\r", idx + 2)) if pos != -1]
      idx = min(stops) if stops else length
    else:
      out.append(raw[idx])
      idx += 1
  return "".join(out)


def _load_jsonc_object(path: Path) -> dict[str, object]:
  return decoders.load_json_object(_strip_jsonc_comments(path.read_text(encoding="utf-8")))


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
    rel = stack.pop()
    if rel in visited:
      continue
    visited.add(rel)
    cfg_path = repo_root / rel
    data = _load_jsonc_object(cfg_path)
    for ref in cast("list[dict[str, str]]", data.get("references", [])):
      target = (cfg_path.parent / ref["path"]).resolve()
      if target.is_dir():
        target /= "tsconfig.json"
      stack.append(target.relative_to(repo_root).as_posix())
  return visited


def _collect_hook_python_scripts(node: object) -> list[str]:
  if isinstance(node, dict):
    mapping = cast("dict[str, object]", node)
    cmd = mapping.get("command")
    scripts = (
      [tok for tok in shlex.split(cmd) if tok.endswith(".py")] if isinstance(cmd, str) else []
    )
    for val in mapping.values():
      scripts.extend(_collect_hook_python_scripts(val))
    return scripts
  if isinstance(node, list):
    out: list[str] = []
    for item in cast("list[object]", node):
      out.extend(_collect_hook_python_scripts(item))
    return out
  return []


def _write_minimal_repo(root: Path, ci_toml_body: str) -> Path:
  (root / ".github" / "actions" / "setup-node").mkdir(parents=True, exist_ok=True)
  (root / ".github" / "workflows").mkdir(parents=True, exist_ok=True)
  (root / "src").mkdir(parents=True, exist_ok=True)
  (root / "package.json").write_text("{}\n", encoding="utf-8")
  (root / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  (root / ".github" / "workflows" / "ci.yaml").write_text("", encoding="utf-8")
  cfg_path = root / ".github" / "ci.toml"
  cfg_path.write_text(ci_toml_body, encoding="utf-8")
  return cfg_path


def _parse_semver(version: str) -> tuple[int, int, int]:
  major, minor, patch = version.split(".")
  return int(major), int(minor), int(patch)


def _index_mise_lock(lock_path: Path) -> dict[str, dict[str, object]]:
  raw_lock = decoders.load_toml_object(lock_path.read_text(encoding="utf-8"))
  raw_tools = cast("dict[str, list[dict[str, object]]]", raw_lock["tools"])
  return {str(entry["backend"]): entry for entries in raw_tools.values() for entry in entries}


def test_live_ci_config_workflow_sync_and_justfile_command_parity() -> None:
  live_cfg = config.load_config()
  assert generator.check_or_write_workflow(check_only=True) is None
  assert agents_md.check_agents_md() is None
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
  assert recipes["install"][0] == "npm ci"
  assert deps["fix"] == ("fix-ci", "fix-lint", "fix-format")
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

  ci_normalized = {
    name: (tuple(cmd.replace(" --offline ", " ") for cmd in cmds) if name == "check-deny" else cmds)
    for name, cmds in recipes.items()
  }
  for job in live_cfg.jobs:
    targets = COMPOSITE_JOB_TARGETS.get(job.id, (job.id,))
    expected_run = tuple(cmd for target in targets for cmd in ci_normalized[target])
    assert job.run == expected_run, f"justfile command drift for CI job '{job.id}'"
    merged_env = {k: v for target in targets for k, v in recipe_envs[target].items()}
    assert job.env == merged_env, f"justfile [env(...)] drift for CI job '{job.id}'"


def _find_bash_binary() -> str | None:
  if os.name != "nt":
    return shutil.which("bash")
  roots: list[Path] = []
  git_exe = shutil.which("git")
  if git_exe is not None:
    roots.extend(Path(git_exe).resolve().parents)
  exec_proc = subprocess.run(["git", "--exec-path"], check=False, capture_output=True, text=True)
  if exec_proc.returncode == 0 and exec_proc.stdout.strip():
    roots.extend(Path(exec_proc.stdout.strip()).resolve().parents)
  for parent in roots:
    for rel in ("bin/bash.exe", "usr/bin/bash.exe"):
      candidate = parent / rel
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


def test_setup_rust_action_resolves_single_and_multiline_rust_toolchain_toml(
  tmp_path: Path,
) -> None:
  bash_bin = _find_bash_binary()
  assert bash_bin is not None
  action_text = (config.REPO_ROOT / ".github" / "actions" / "setup-rust" / "action.yaml").read_text(
    encoding="utf-8"
  )
  script = _extract_setup_rust_resolve_script(action_text)

  rust_tc = decoders.load_toml_object(
    (config.REPO_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
  )
  tc_table = cast("dict[str, object]", rust_tc["toolchain"])
  expected_channel = str(tc_table["channel"])

  live_out = tmp_path / "live_out.txt"
  res_live = subprocess.run(
    [bash_bin, "-c", script],
    cwd=config.REPO_ROOT,
    env={
      **os.environ,
      "INPUT_TOOLCHAIN": "",
      "INPUT_COMPONENTS": "rustfmt",
      "GITHUB_OUTPUT": str(live_out),
    },
    check=False,
    capture_output=True,
    text=True,
  )
  assert res_live.returncode == 0, res_live.stderr
  assert live_out.read_text(encoding="utf-8").splitlines() == [
    f"toolchain={expected_channel}",
    "components=rustfmt,clippy",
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
  res_multi = subprocess.run(
    [bash_bin, "-c", script],
    cwd=multi_dir,
    env={
      **os.environ,
      "INPUT_TOOLCHAIN": "",
      "INPUT_COMPONENTS": "",
      "GITHUB_OUTPUT": str(multi_out),
    },
    check=False,
    capture_output=True,
    text=True,
  )
  assert res_multi.returncode == 0, res_multi.stderr
  assert multi_out.read_text(encoding="utf-8").splitlines() == [
    "toolchain=1.100.1",
    "components=clippy,miri",
    "targets=wasm32-unknown-unknown",
  ]


def test_four_way_exact_semver_toolchain_and_lockfile_parity() -> None:
  live_cfg = config.load_config()
  rust_tc = decoders.load_toml_object(
    (config.REPO_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")
  )
  tc_table = cast("dict[str, object]", rust_tc["toolchain"])
  assert _is_exact_semver(str(tc_table["channel"]))
  assert "wasm32-unknown-unknown" in cast("list[str]", tc_table["targets"])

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

  mise_cfg = decoders.load_toml_object((config.REPO_ROOT / "mise.toml").read_text(encoding="utf-8"))
  mise_settings = cast("dict[str, object]", mise_cfg["settings"])
  assert mise_settings["lockfile"] is True
  assert (
    tuple(sorted(cast("list[str]", mise_settings["lockfile_platforms"]))) == REQUIRED_MISE_PLATFORMS
  )
  assert cast("dict[str, object]", mise_settings["python"])["compile"] is False

  mise_tools = cast("dict[str, str]", mise_cfg["tools"])
  for tool_id, version in mise_tools.items():
    assert _is_exact_semver(version), f"Non-exact semver for '{tool_id}': {version}"
  assert _parse_semver(mise_tools["aqua:casey/just"]) >= MIN_JUST_VERSION

  lock_by_backend = _index_mise_lock(config.REPO_ROOT / "mise.lock")
  assert set(lock_by_backend) == set(mise_tools)
  for backend, expected_ver in mise_tools.items():
    locked_entry = lock_by_backend[backend]
    assert locked_entry["version"] == expected_ver
    for platform in REQUIRED_MISE_PLATFORMS:
      plat_table = cast("dict[str, str]", locked_entry[f"platforms.{platform}"])
      assert plat_table["checksum"].startswith("sha256:")
      assert plat_table["url"].startswith("https://")

  release_env = _extract_top_level_yaml_env(
    config.REPO_ROOT / ".github" / "workflows" / "release.yaml"
  )
  assert live_cfg.env["NODE_VERSION"] == mise_tools["core:node"] == release_env["NODE_VERSION"]
  assert (
    live_cfg.env["PYTHON_VERSION"] == mise_tools["core:python"] == release_env["PYTHON_VERSION"]
  )
  assert live_cfg.env["UV_VERSION"] == mise_tools["aqua:astral-sh/uv"]

  installed_tools = {
    tc.with_args["tool"].split("@", 1)[0]: tc.with_args["tool"].split("@", 1)[1]
    for job in live_cfg.jobs
    for tc in job.toolchains
    if "@" in tc.with_args.get("tool", "")
  }
  assert installed_tools["cargo-deny"] == mise_tools["aqua:EmbarkStudios/cargo-deny"]
  assert installed_tools["cargo-nextest"] == mise_tools["aqua:nextest-rs/nextest/cargo-nextest"]
  assert installed_tools["just"] == mise_tools["aqua:casey/just"]

  pyproject = decoders.load_toml_object(
    (config.REPO_ROOT / "pyproject.toml").read_text(encoding="utf-8")
  )
  dev_deps = cast("list[str]", cast("dict[str, object]", pyproject["dependency-groups"])["dev"])
  for dep in dev_deps:
    assert _is_exact_py_dep(dep)


def test_ignore_sync_and_nightly_pin_and_locked_flags() -> None:
  assert _non_comment_ignore_lines(
    config.REPO_ROOT / ".htmlvalidateignore"
  ) == _non_comment_ignore_lines(config.REPO_ROOT / ".gitignore")

  live_cfg = config.load_config()
  ci_nightly = live_cfg.env["RUST_NIGHTLY_TOOLCHAIN"]
  assert _is_nightly_pin(ci_nightly)

  vscode_settings = _load_jsonc_object(config.REPO_ROOT / ".vscode" / "settings.json")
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


def test_action_sha_pinning_timeouts_and_jsonc_stripping() -> None:
  live_cfg = config.load_config()
  for job in live_cfg.jobs:
    assert job.timeout_minutes >= 1
    for tc in job.toolchains:
      if not tc.uses.startswith("$/"):
        assert _is_pinned_action(tc.uses)

  for action_yaml in sorted((config.REPO_ROOT / ".github" / "actions").glob("*/action.yaml")):
    for line in action_yaml.read_text(encoding="utf-8").splitlines():
      uses_target = _extract_uses_target(line)
      if uses_target is not None and not uses_target.startswith("$/"):
        assert _is_pinned_action(uses_target)

  parsed_jsonc = decoders.load_json_object(
    _strip_jsonc_comments(
      "{\n  // header: https://example.com\n"
      '  "url": "https://example.com//path", // trailing comment\n  "n": 1\n}'
    )
  )
  assert parsed_jsonc == {"url": "https://example.com//path", "n": 1}


def test_ci_and_justfile_cover_all_workspace_crates_tsconfigs_tests_and_hooks() -> None:
  live_cfg = config.load_config()
  cargo_raw = decoders.load_toml_object(
    (config.REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
  )
  members = cast("list[str]", cast("dict[str, object]", cargo_raw["workspace"])["members"])
  assert members

  for member in members:
    manifest_jobs = {
      item.job.id
      for item in detect.evaluate_changes(
        live_cfg, "pull_request", (f"{member}/Cargo.toml",)
      ).decisions
      if item.run
    }
    for required in (
      "check-format-rust",
      "check-lint-rust",
      "check-tests-python",
      "check-tests-rust",
      "check-deep",
      "check-deny",
      "build-release",
    ):
      assert required in manifest_jobs

    src_rel = (
      f"{member}/src/lib.rs"
      if (config.REPO_ROOT / member / "src" / "lib.rs").is_file()
      else f"{member}/src/main.rs"
    )
    src_jobs = {
      item.job.id
      for item in detect.evaluate_changes(live_cfg, "pull_request", (src_rel,)).decisions
      if item.run
    }
    for required in (
      "check-format-rust",
      "check-lint-rust",
      "check-tests-rust",
      "check-deep",
      "build-release",
    ):
      assert required in src_jobs

  recipes, _, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
  tsc_seeds = [tok for tok in shlex.split(recipes["check-types-ts"][0]) if tok.endswith(".json")]
  covered_tsconfigs = _expand_tsconfig_references(config.REPO_ROOT, tsc_seeds)
  for rel_cfg in _discover_repo_tsconfigs(config.REPO_ROOT):
    ts_jobs = {
      item.job.id
      for item in detect.evaluate_changes(live_cfg, "pull_request", (rel_cfg,)).decisions
      if item.run
    }
    for required in ("check-types-ts", "check-lint-ts", "check-tests-python"):
      assert required in ts_jobs
    if rel_cfg != "tsconfig.base.json":
      assert rel_cfg in covered_tsconfigs

  pyproject = decoders.load_toml_object(
    (config.REPO_ROOT / "pyproject.toml").read_text(encoding="utf-8")
  )
  pytest_opts = cast("dict[str, object]", cast("dict[str, object]", pyproject["tool"])["pytest"])[
    "ini_options"
  ]
  testpaths = [
    Path(entry) for entry in cast("list[str]", cast("dict[str, object]", pytest_opts)["testpaths"])
  ]
  for scan_dir in ("tools", ".agents"):
    assert not list((config.REPO_ROOT / scan_dir).rglob("test_*.py"))
    for test_file in sorted((config.REPO_ROOT / scan_dir).rglob("*_test.py")):
      rel_test = test_file.relative_to(config.REPO_ROOT)
      assert any(rel_test.is_relative_to(root) for root in testpaths)

  hooks_path = config.REPO_ROOT / ".agents" / "hooks.json"
  py_scripts = _collect_hook_python_scripts(
    decoders.load_json_object(hooks_path.read_text(encoding="utf-8"))
  )
  assert py_scripts
  for rel_script in py_scripts:
    assert (hooks_path.parent / rel_script).is_file()


def test_hooks_json_and_ruff_toml_enforce_uniform_py315_target() -> None:
  live_cfg = config.load_config()
  for trigger_file in (".agents/hooks.json", ".ruff.toml"):
    scheduled = {
      item.job.id
      for item in detect.evaluate_changes(live_cfg, "pull_request", (trigger_file,)).decisions
      if item.run
    }
    assert "check-tests-python" in scheduled

  ruff_cfg = decoders.load_toml_object(
    (config.REPO_ROOT / ".ruff.toml").read_text(encoding="utf-8")
  )
  assert ruff_cfg.get("target-version") == "py315"
  assert "per-file-target-version" not in ruff_cfg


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
  )
  for body, expected_err in cases:
    cfg_file = _write_minimal_repo(tmp_path, MINIMAL_TOML_HEADER + body)
    with pytest.raises(ValueError, match=expected_err):
      config.load_config(cfg_file, tmp_path)


@given(
  bad_pat=st.one_of(
    st.just(""),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"./{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"/{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"{s}/"),
    st.text(min_size=1, max_size=12, alphabet="abc_-").map(lambda s: f"src\\{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc_-").map(lambda s: f"src/*.{{{s},ts}}"),
  )
)
def test_validate_pattern_rejects_non_canonical_or_brace_globs(bad_pat: str) -> None:
  escaped_pat = bad_pat.replace("\\", "\\\\")
  raw_toml = (
    'name = "CI"\n'
    f'always_trigger_paths = ["{escaped_pat}"]\n'
    "[env]\n"
    'K = "1"\n'
    "[toolchains.node]\n"
    'name = "Node"\n'
    'uses = "$/.github/actions/setup-node"\n'
    "[[matrix_os]]\n"
    'name = "Linux"\n'
    'os = "ubuntu-latest"\n'
    "[[jobs]]\n"
    'id = "j"\n'
    'emoji = "x"\n'
    'toolchains = ["node"]\n'
    'paths = ["justfile"]\n'
    'step_name = "Run"\n'
    'run = ["echo ok"]\n'
  )
  with pytest.raises(ValueError, match=r"(Non-canonical CI path|Unsupported glob syntax)"):
    config.parse_config(raw_toml, repo_root=config.REPO_ROOT)
