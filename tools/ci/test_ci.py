"""Unit tests for the declarative CI compiler, change detector, gate, cleanup helper, and 4-way parity."""

import io
import json
import os
import re
import shlex
import subprocess
import tempfile
import tomllib
import unittest
import venv
from pathlib import Path
from typing import cast
from unittest.mock import patch

from tools.ci import agents_md, clean, config, detect, gate, generator


COMPOSITE_JOB_TARGETS: dict[str, tuple[str, ...]] = {
  "build-release": ("build-ui", "check-embed", "build-server-release"),
}
ALLOWED_JUST_BINARIES = frozenset({"cargo", "cargo-deny", "just", "node", "npm", "npx", "uv"})
FORBIDDEN_SHELL_SNIPPETS = ("&&", "||", ";", "|", ">", "<", "$(", "`", "target/release/", "target\\release\\")
REQUIRED_MISE_PLATFORMS = ("linux-arm64", "linux-x64", "macos-arm64", "windows-x64")
MIN_JUST_VERSION = (1, 57, 0)

EXACT_SEMVER_RE = re.compile(r"^\d+\.\d+\.\d+$")
EXACT_PY_DEP_RE = re.compile(r"^[a-z0-9-]+==\d+\.\d+\.\d+$")
NIGHTLY_PIN_RE = re.compile(r"^nightly-\d{4}-\d{2}-\d{2}$")
CARGO_LOCKED_CMD_RE = re.compile(
  r"^(?:cargo\s+(?:\+\S+\s+)?(?:build|clippy|doc|fetch|install|miri\s+test|nextest\s+run|run|test)|cargo-deny(?:\s+--\S+)*\s+check)\b"
)
JSONC_TOKEN_RE = re.compile(r'"(?:\\.|[^"\\])*"|//[^\r\n]*')
USES_LINE_RE = re.compile(r"^\s*(?:-\s*)?uses:\s*([^\s#]+)")
PINNED_ACTION_RE = re.compile(r"^[^/]+/[^@]+@[0-9a-f]{40}$")
IGNORED_SCAN_DIRS = frozenset({".git", ".hypothesis", ".pytest_cache", ".venv", "node_modules", "target"})


def _dump_justfile(justfile_path: Path) -> dict[str, object]:
  raw = subprocess.check_output(  # noqa: S603
    ["just", "--justfile", str(justfile_path), "--dump", "--dump-format", "json"],  # noqa: S607
    text=True,
    encoding="utf-8",
  )
  return cast("dict[str, object]", json.loads(raw))


def _extract_just_recipes(
  dump: dict[str, object],
) -> tuple[dict[str, tuple[str, ...]], dict[str, tuple[str, ...]], dict[str, dict[str, str]]]:
  raw_recipes = cast("dict[str, dict[str, object]]", dump["recipes"])
  commands: dict[str, tuple[str, ...]] = {}
  deps: dict[str, tuple[str, ...]] = {}
  envs: dict[str, dict[str, str]] = {}
  for name, entry in raw_recipes.items():
    body = cast("list[list[object]]", entry["body"])
    lines: list[str] = []
    for line_parts in body:
      rendered = "".join(str(part) for part in line_parts).strip()
      if rendered:
        lines.append(rendered)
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
    if not in_env:
      continue
    if not line.strip() or line.lstrip().startswith("#"):
      continue
    if not line.startswith("  "):
      break
    key, _, raw_val = line.strip().partition(":")
    env_map[key.strip()] = raw_val.strip().strip('"')
  return env_map


def _non_comment_ignore_lines(path: Path) -> list[str]:
  return [
    line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip() and not line.strip().startswith("#")
  ]


def _strip_jsonc_comments(raw: str) -> str:
  return JSONC_TOKEN_RE.sub(lambda match: match.group(0) if match.group(0).startswith('"') else "", raw)


def _load_jsonc_object(path: Path) -> dict[str, object]:
  return cast("dict[str, object]", json.loads(_strip_jsonc_comments(path.read_text(encoding="utf-8"))))


def _discover_repo_tsconfigs(repo_root: Path) -> list[str]:
  found: list[str] = []
  for current_root, dirnames, filenames in os.walk(repo_root):
    dirnames[:] = sorted(name for name in dirnames if name not in IGNORED_SCAN_DIRS)
    for filename in sorted(filenames):
      if filename.startswith("tsconfig") and filename.endswith(".json"):
        rel = (Path(current_root) / filename).relative_to(repo_root).as_posix()
        found.append(rel)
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
    raw_refs = cast("list[dict[str, str]]", data.get("references", []))
    for ref in raw_refs:
      target = (cfg_path.parent / ref["path"]).resolve()
      if target.is_dir():
        target /= "tsconfig.json"
      stack.append(target.relative_to(repo_root).as_posix())
  return visited


def _collect_hook_python_scripts(node: object) -> list[str]:
  if isinstance(node, dict):
    mapping = cast("dict[str, object]", node)
    cmd = mapping.get("command")
    scripts = [tok for tok in shlex.split(cmd) if tok.endswith(".py")] if isinstance(cmd, str) else []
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
  (root / ".github" / "actions" / "setup-node" / "action.yaml").write_text("name: node\n", encoding="utf-8")
  (root / ".github" / "workflows" / "ci.yaml").write_text("", encoding="utf-8")
  cfg_path = root / ".github" / "ci.toml"
  cfg_path.write_text(ci_toml_body, encoding="utf-8")
  return cfg_path


def _parse_semver(version: str) -> tuple[int, int, int]:
  major, minor, patch = version.split(".")
  return int(major), int(minor), int(patch)


def _index_mise_lock(lock_path: Path) -> dict[str, dict[str, object]]:
  raw_lock = tomllib.loads(lock_path.read_text(encoding="utf-8"))
  raw_tools = cast("dict[str, list[dict[str, object]]]", raw_lock["tools"])
  by_backend: dict[str, dict[str, object]] = {}
  for entries in raw_tools.values():
    for entry in entries:
      by_backend[str(entry["backend"])] = entry
  return by_backend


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


class TestCiPackage(unittest.TestCase):
  def test_live_ci_config_workflow_sync_and_justfile_command_parity(self) -> None:
    live_cfg = config.load_config()
    self.assertIsNone(generator.check_or_write_workflow(check_only=True))
    self.assertIsNone(agents_md.check_agents_md())
    self.assertFalse((config.REPO_ROOT / "Makefile").exists())
    self.assertFalse((config.REPO_ROOT / "requirements-dev.txt").exists())

    rendered_yaml = generator.render_workflow(live_cfg)
    self.assertNotIn("\n  push:\n", rendered_yaml)
    self.assertIn("fetch-depth: ${{ github.event_name != 'pull_request' && 1 || 0 }}", rendered_yaml)
    self.assertIn("defaults:\n  run:\n    shell: bash\n", rendered_yaml)
    self.assertIn("  ci-gate:\n", rendered_yaml)
    self.assertIn("\n    if: always()\n    steps:\n      - name: 🛒 Checkout repo\n", rendered_yaml)
    build_release_job = next(job for job in live_cfg.jobs if job.id == "build-release")
    self.assertTrue(build_release_job.os_matrix)

    justfile_path = config.REPO_ROOT / "justfile"
    justfile_text = justfile_path.read_text(encoding="utf-8")
    self.assertIn('[windows]\nset shell := ["cmd.exe", "/d", "/c"]\n', justfile_text)
    self.assertNotIn("install-node", justfile_text)

    dump = _dump_justfile(justfile_path)
    if os.name == "nt":
      settings = cast("dict[str, object]", dump["settings"])
      self.assertEqual(settings["shell"], {"command": "cmd.exe", "arguments": ["/d", "/c"]})

    recipes, _, recipe_envs = _extract_just_recipes(dump)
    for recipe_name, cmds in recipes.items():
      for cmd in cmds:
        first_tok = cmd.split(" ", 1)[0]
        self.assertIn(first_tok, ALLOWED_JUST_BINARIES, f"Non-binary command in justfile '{recipe_name}': {cmd}")
        for bad in FORBIDDEN_SHELL_SNIPPETS:
          self.assertNotIn(bad, cmd, f"Forbidden shell construct '{bad}' in justfile '{recipe_name}': {cmd}")
        self.assertNotIn("'*", cmd, f"Single-quoted glob in justfile '{recipe_name}': {cmd}")

    ci_normalized = {
      name: (tuple(cmd.replace(" --offline ", " ") for cmd in cmds) if name == "check-deny" else cmds)
      for name, cmds in recipes.items()
    }
    for job in live_cfg.jobs:
      targets = COMPOSITE_JOB_TARGETS.get(job.id, (job.id,))
      expected_run = tuple(cmd for target in targets for cmd in ci_normalized[target])
      self.assertEqual(job.run, expected_run, f"justfile command drift for CI job '{job.id}'")
      merged_env = {k: v for target in targets for k, v in recipe_envs[target].items()}
      self.assertEqual(job.env, merged_env, f"justfile [env(...)] drift for CI job '{job.id}'")

  def test_four_way_exact_semver_toolchain_and_lockfile_parity(self) -> None:
    live_cfg = config.load_config()
    rust_tc = tomllib.loads((config.REPO_ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"))
    tc_table = cast("dict[str, object]", rust_tc["toolchain"])
    rust_channel = str(tc_table["channel"])
    self.assertRegex(rust_channel, EXACT_SEMVER_RE)
    self.assertIn("wasm32-unknown-unknown", cast("list[str]", tc_table["targets"]))

    setup_rust_text = (config.REPO_ROOT / ".github" / "actions" / "setup-rust" / "action.yaml").read_text(encoding="utf-8")
    expected_toolchain_input = (
      "  toolchain:\n"
      "    description: Rust toolchain channel or pinned date (empty inherits rust-toolchain.toml)\n"
      "    required: false\n"
      '    default: ""\n'
    )
    self.assertIn(expected_toolchain_input, setup_rust_text)

    mise_cfg = tomllib.loads((config.REPO_ROOT / "mise.toml").read_text(encoding="utf-8"))
    mise_settings = cast("dict[str, object]", mise_cfg["settings"])
    self.assertIs(mise_settings["lockfile"], True)
    self.assertEqual(tuple(sorted(cast("list[str]", mise_settings["lockfile_platforms"]))), REQUIRED_MISE_PLATFORMS)
    self.assertIs(cast("dict[str, object]", mise_settings["python"])["compile"], False)

    mise_tools = cast("dict[str, str]", mise_cfg["tools"])
    for tool_id, version in mise_tools.items():
      self.assertRegex(version, EXACT_SEMVER_RE, f"Non-exact semver for '{tool_id}' in mise.toml: {version}")
    self.assertGreaterEqual(_parse_semver(mise_tools["aqua:casey/just"]), MIN_JUST_VERSION)

    lock_by_backend = _index_mise_lock(config.REPO_ROOT / "mise.lock")
    self.assertEqual(set(lock_by_backend), set(mise_tools))
    for backend, expected_ver in mise_tools.items():
      locked_entry = lock_by_backend[backend]
      self.assertEqual(locked_entry["version"], expected_ver)
      for platform in REQUIRED_MISE_PLATFORMS:
        plat_table = cast("dict[str, str]", locked_entry[f"platforms.{platform}"])
        self.assertTrue(plat_table["checksum"].startswith("sha256:"))
        self.assertTrue(plat_table["url"].startswith("https://"))

    release_env = _extract_top_level_yaml_env(config.REPO_ROOT / ".github" / "workflows" / "release.yaml")
    self.assertEqual(live_cfg.env["NODE_VERSION"], mise_tools["core:node"])
    self.assertEqual(release_env["NODE_VERSION"], mise_tools["core:node"])
    self.assertEqual(live_cfg.env["PYTHON_VERSION"], mise_tools["core:python"])
    self.assertEqual(release_env["PYTHON_VERSION"], mise_tools["core:python"])
    self.assertEqual(live_cfg.env["UV_VERSION"], mise_tools["aqua:astral-sh/uv"])

    installed_tools = {
      tc.with_args["tool"].split("@", 1)[0]: tc.with_args["tool"].split("@", 1)[1]
      for job in live_cfg.jobs
      for tc in job.toolchains
      if "@" in tc.with_args.get("tool", "")
    }
    self.assertEqual(installed_tools["cargo-deny"], mise_tools["aqua:EmbarkStudios/cargo-deny"])
    self.assertEqual(installed_tools["cargo-nextest"], mise_tools["aqua:nextest-rs/nextest/cargo-nextest"])

    pyproject = tomllib.loads((config.REPO_ROOT / "pyproject.toml").read_text(encoding="utf-8"))
    dev_deps = cast("list[str]", cast("dict[str, object]", pyproject["dependency-groups"])["dev"])
    for dep in dev_deps:
      self.assertRegex(dep, EXACT_PY_DEP_RE, f"Unpinned Python dev dependency in pyproject.toml: {dep}")

  def test_htmlvalidateignore_matches_gitignore(self) -> None:
    gitignore = _non_comment_ignore_lines(config.REPO_ROOT / ".gitignore")
    htmlvalidateignore = _non_comment_ignore_lines(config.REPO_ROOT / ".htmlvalidateignore")
    self.assertEqual(htmlvalidateignore, gitignore)

  def test_nightly_toolchain_pin_and_locked_commands(self) -> None:
    live_cfg = config.load_config()
    ci_nightly = live_cfg.env["RUST_NIGHTLY_TOOLCHAIN"]
    self.assertRegex(ci_nightly, NIGHTLY_PIN_RE)

    vscode_settings = _load_jsonc_object(config.REPO_ROOT / ".vscode" / "settings.json")
    self.assertEqual(vscode_settings["rust-analyzer.rustfmt.extraArgs"], [f"+{ci_nightly}"])

    recipes, _, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
    self.assertTrue(recipes["check-format-rust"][0].startswith(f"cargo +{ci_nightly} fmt "))
    for target, cmds in recipes.items():
      for cmd in cmds:
        if CARGO_LOCKED_CMD_RE.match(cmd):
          self.assertIn("--locked", cmd, f"Missing --locked in justfile recipe '{target}': {cmd}")

    for job in live_cfg.jobs:
      for cmd in job.run:
        if CARGO_LOCKED_CMD_RE.match(cmd):
          self.assertIn("--locked", cmd, f"Missing --locked in CI job '{job.id}': {cmd}")

  def test_ci_and_justfile_cover_all_workspace_crates_and_tsconfigs(self) -> None:
    live_cfg = config.load_config()
    cargo_raw = tomllib.loads((config.REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    workspace = cast("dict[str, object]", cargo_raw["workspace"])
    members = cast("list[str]", workspace["members"])
    self.assertTrue(members, "Cargo.toml must declare workspace members")

    for member in members:
      manifest_rel = f"{member}/Cargo.toml"
      manifest_plan = detect.evaluate_changes(live_cfg, "pull_request", (manifest_rel,))
      manifest_jobs = {item.job.id for item in manifest_plan.decisions if item.run}
      for required in (
        "check-format-rust",
        "check-lint-rust",
        "check-tests-python",
        "check-tests-rust",
        "check-deep",
        "check-deny",
        "build-release",
      ):
        self.assertIn(required, manifest_jobs, f"Workspace manifest '{manifest_rel}' missing CI job '{required}'")

      src_candidate = (
        f"{member}/src/lib.rs" if (config.REPO_ROOT / member / "src" / "lib.rs").is_file() else f"{member}/src/main.rs"
      )
      src_plan = detect.evaluate_changes(live_cfg, "pull_request", (src_candidate,))
      src_jobs = {item.job.id for item in src_plan.decisions if item.run}
      for required in ("check-format-rust", "check-lint-rust", "check-tests-rust", "check-deep", "build-release"):
        self.assertIn(required, src_jobs, f"Workspace source '{src_candidate}' missing CI job '{required}'")

    for npm_manifest in ("package.json", "fractal-explorer-ui/package.json"):
      npm_plan = detect.evaluate_changes(live_cfg, "pull_request", (npm_manifest,))
      npm_jobs = {item.job.id for item in npm_plan.decisions if item.run}
      self.assertIn("check-tests-python", npm_jobs, f"npm manifest '{npm_manifest}' missing CI job 'check-tests-python'")

    recipes, _, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
    tsc_tokens = shlex.split(recipes["check-types-ts"][0])
    tsc_seeds = [tok for tok in tsc_tokens if tok.endswith(".json")]
    covered_tsconfigs = _expand_tsconfig_references(config.REPO_ROOT, tsc_seeds)

    all_tsconfigs = _discover_repo_tsconfigs(config.REPO_ROOT)
    self.assertTrue(all_tsconfigs, "Expected at least one tsconfig*.json in repository")
    for rel_cfg in all_tsconfigs:
      ts_plan = detect.evaluate_changes(live_cfg, "pull_request", (rel_cfg,))
      ts_jobs = {item.job.id for item in ts_plan.decisions if item.run}
      for required in ("check-types-ts", "check-lint-ts", "check-tests-python"):
        self.assertIn(required, ts_jobs, f"TS config '{rel_cfg}' missing CI job '{required}'")
      if rel_cfg != "tsconfig.base.json":
        self.assertIn(rel_cfg, covered_tsconfigs, f"TS config '{rel_cfg}' is not built by justfile check-types-ts")

  def test_config_rejects_cycles_unknown_deps_unused_items_and_missing_paths(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      cases: tuple[tuple[str, str], ...] = (
        (
          """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
needs = ["b"]
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]

[[jobs]]
id = "b"
emoji = "🅱️"
toolchains = ["node"]
needs = ["a"]
paths = ["src/**"]
step_name = "Run B"
run = ["echo b"]
""",
          "Cycle detected",
        ),
        (
          """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["src/**"]
step_name = "Run A"
run = ["echo a"]
""",
          "Unused path_groups",
        ),
        (
          """
[toolchains.extra]
name = "Unused"
uses = "actions/checkout@v7"

[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
          "Unused toolchains",
        ),
        (
          """
[toolchains.broken]
name = "Broken"
uses = "$/.github/actions/missing-action"

[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node", "broken"]
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
          "missing-action",
        ),
        (
          """
[toolchains.legacy]
name = "Legacy"
uses = "./.github/actions/setup-node"

[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node", "legacy"]
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
          "self-repository syntax",
        ),
        (
          """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["@node", "does-not-exist.json"]
step_name = "Run A"
run = ["echo a"]
""",
          "does not exist",
        ),
        (
          """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
needs = ["missing-job"]
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
          "depends on unknown job",
        ),
        (
          """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["@node", "src/*.{ts,js}"]
step_name = "Run A"
run = ["echo a"]
""",
          "Unsupported glob syntax",
        ),
        (
          """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["./package.json"]
step_name = "Run A"
run = ["echo a"]
""",
          "Non-canonical CI path",
        ),
      )
      for body, expected_err in cases:
        cfg_file = _write_minimal_repo(root, MINIMAL_TOML_HEADER + body)
        with self.assertRaisesRegex(ValueError, expected_err):
          config.load_config(cfg_file, root)

  def test_job_fetch_depth_and_env_validation_and_rendering(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      valid_cfg_path = _write_minimal_repo(
        root,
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
      )
      loaded = config.load_config(valid_cfg_path, root)
      self.assertEqual(loaded.jobs[0].fetch_depth, 0)
      self.assertEqual(loaded.jobs[0].env, {"CUSTOM_FLAG": "1"})
      rendered = generator.render_workflow(loaded)
      self.assertIn('    env:\n      CUSTOM_FLAG: "1"\n', rendered)
      self.assertIn("        with:\n          fetch-depth: 0\n          persist-credentials: false\n", rendered)

      bad_fetch = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
fetch_depth = -1
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "fetch_depth must be a non-negative integer"):
        config.load_config(bad_fetch, root)

      bad_env = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
env = { BAD = 1 }
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "env entries must map non-empty strings"):
        config.load_config(bad_env, root)

    dumped = generator.dump_yaml(
      {
        "colon": "Check lint: oxlint",
        "persist": False,
        "uses": generator.CommentedScalar("actions/checkout@" + "a" * 40, "v7.0.1"),
        "items": [generator.FlowMap({"label": "a, b", "os": "ubuntu-latest"})],
      }
    )
    self.assertIn('colon: "Check lint: oxlint"', dumped)
    self.assertIn("persist: false", dumped)
    self.assertIn(f"uses: actions/checkout@{'a' * 40} # v7.0.1", dumped)
    self.assertIn('  - { label: "a, b", os: ubuntu-latest }', dumped)

  def test_change_detection_modes(self) -> None:
    live_cfg = config.load_config()
    dispatch_plan = detect.evaluate_changes(live_cfg, "workflow_dispatch", ())
    self.assertTrue(all(item.run for item in dispatch_plan.decisions))

    infra_plan = detect.evaluate_changes(live_cfg, "pull_request", (".github/ci.toml",))
    self.assertTrue(all(item.run for item in infra_plan.decisions))

    rust_only_plan = detect.evaluate_changes(live_cfg, "pull_request", ("crates/fractal_server/src/main.rs",))
    scheduled = {item.job.id for item in rust_only_plan.decisions if item.run}
    self.assertEqual(
      scheduled,
      {"check-spelling", "check-format-rust", "check-lint-rust", "check-tests-rust", "check-deep", "build-release"},
    )
    summary = detect.render_detection_summary(rust_only_plan)
    self.assertIn("**6 / 22**", summary)
    self.assertIn("`crates/fractal_server/src/main.rs`", summary)

    lock_plan = detect.evaluate_changes(live_cfg, "pull_request", ("Cargo.lock",))
    lock_scheduled = {item.job.id for item in lock_plan.decisions if item.run}
    self.assertIn("check-deny", lock_scheduled)

    with patch.object(detect.subprocess, "check_output", return_value="old/a.ts\0new/a.ts\0") as mock_git:
      diff_paths = detect.collect_pr_changed_files(config.REPO_ROOT, "main")
    self.assertEqual(diff_paths, ("new/a.ts", "old/a.ts"))
    self.assertIn("--no-renames", mock_git.call_args.args[0])

    with self.assertRaisesRegex(ValueError, "Invalid GITHUB_BASE_REF"):
      detect.collect_pr_changed_files(config.REPO_ROOT, "--evil-flag")

  def test_gate_evaluates_success_skips_and_non_leaf_or_upstream_failures(self) -> None:
    live_cfg = config.load_config()
    outputs = {job.id: ("true" if job.id == "check-format-oxfmt" else "false") for job in live_cfg.jobs}

    passing_needs: dict[str, object] = {
      "determine-which-jobs": {"result": "success", "outputs": outputs},
      **{job.id: {"result": "success" if job.id == "check-format-oxfmt" else "skipped"} for job in live_cfg.jobs},
    }
    pass_report = gate.evaluate_gate(live_cfg, passing_needs)
    self.assertTrue(pass_report.passed)
    self.assertIn("✅ All Checks Passed", gate.render_gate_summary(pass_report))

    non_leaf_fail_needs: dict[str, object] = {
      "determine-which-jobs": {"result": "success", "outputs": outputs},
      **{job.id: {"result": "failure" if job.id == "check-format-oxfmt" else "skipped"} for job in live_cfg.jobs},
    }
    fail_report = gate.evaluate_gate(live_cfg, non_leaf_fail_needs)
    self.assertFalse(fail_report.passed)
    self.assertIn("❌ CI Gate Failed", gate.render_gate_summary(fail_report))

    blocked_outputs = dict(outputs, **{"check-lint-ts": "true"})
    blocked_needs: dict[str, object] = {
      **non_leaf_fail_needs,
      "determine-which-jobs": {"result": "success", "outputs": blocked_outputs},
    }
    blocked_report = gate.evaluate_gate(live_cfg, blocked_needs)
    self.assertFalse(blocked_report.passed)
    lint_row = next(row for row in blocked_report.rows if row.job.id == "check-lint-ts")
    self.assertIn("Blocked", lint_row.badge)

    cancelled_needs: dict[str, object] = {
      **passing_needs,
      "check-format-oxfmt": {"result": "cancelled"},
    }
    cancelled_report = gate.evaluate_gate(live_cfg, cancelled_needs)
    self.assertFalse(cancelled_report.passed)
    oxfmt_row = next(row for row in cancelled_report.rows if row.job.id == "check-format-oxfmt")
    self.assertIn("Cancelled", oxfmt_row.badge)

    det_fail_report = gate.evaluate_gate(live_cfg, {"determine-which-jobs": {"result": "failure", "outputs": {}}})
    self.assertFalse(det_fail_report.passed)
    self.assertIn("| — | 🚫 Blocked", gate.render_gate_summary(det_fail_report))

  def test_cli_entrypoints_write_github_outputs_and_summaries(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      tmp_dir = Path(tmp)
      out_file = tmp_dir / "output.txt"
      sum_file = tmp_dir / "summary.md"
      env = {
        "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_OUTPUT": str(out_file),
        "GITHUB_STEP_SUMMARY": str(sum_file),
      }
      with patch.dict(os.environ, env, clear=False), patch("sys.stdout", io.StringIO()):
        detect.main()
      self.assertIn("check-spelling=true\n", out_file.read_text(encoding="utf-8"))
      self.assertIn("## 🔮 CI Change Detection", sum_file.read_text(encoding="utf-8"))

      live_cfg = config.load_config()
      gate_sum = tmp_dir / "gate_summary.md"
      needs_payload = {
        "determine-which-jobs": {"result": "success", "outputs": {job.id: "false" for job in live_cfg.jobs}},
        **{job.id: {"result": "skipped"} for job in live_cfg.jobs},
      }
      gate_env = {"NEEDS_JSON": json.dumps(needs_payload), "GITHUB_STEP_SUMMARY": str(gate_sum)}
      with patch.dict(os.environ, gate_env, clear=False), patch("sys.stdout", io.StringIO()):
        gate.main()
      self.assertIn("✅ All Checks Passed", gate_sum.read_text(encoding="utf-8"))

  def test_agents_md_checks_lf_and_byte_budget(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      path = Path(tmp) / "AGENTS.md"
      self.assertIsNotNone(agents_md.check_agents_md(path))

      path.write_bytes(b"# AGENTS.md\nclean\n")
      self.assertIsNone(agents_md.check_agents_md(path))

      path.write_bytes(b"# AGENTS.md\r\ncrlf\r\n")
      self.assertIn("CRLF", agents_md.check_agents_md(path) or "")

      path.write_bytes(b"a" * agents_md.AGENTS_MD_BYTE_BUDGET)
      self.assertIn("15000", agents_md.check_agents_md(path) or "")

  def test_action_sha_pinning_timeouts_and_jsonc_inline_comments(self) -> None:
    live_cfg = config.load_config()
    rendered_yaml = generator.render_workflow(live_cfg)
    self.assertEqual(rendered_yaml.count("timeout-minutes:"), len(live_cfg.jobs) + 2)
    self.assertRegex(generator.CHECKOUT_ACTION.value, PINNED_ACTION_RE)

    for job in live_cfg.jobs:
      self.assertGreaterEqual(job.timeout_minutes, 1)
      for tc in job.toolchains:
        if not tc.uses.startswith("$/"):
          self.assertRegex(tc.uses, PINNED_ACTION_RE, f"Unpinned action in ci.toml: {tc.uses}")

    for action_yaml in sorted((config.REPO_ROOT / ".github" / "actions").glob("*/action.yaml")):
      for line in action_yaml.read_text(encoding="utf-8").splitlines():
        match = USES_LINE_RE.match(line)
        if match is not None and not match.group(1).startswith("$/"):
          self.assertRegex(match.group(1), PINNED_ACTION_RE, f"Unpinned action in {action_yaml}: {match.group(1)}")

    parsed_jsonc = json.loads(
      _strip_jsonc_comments(
        '{\n  // header: https://example.com\n  "url": "https://example.com//path", // trailing comment\n  "n": 1\n}'
      )
    )
    self.assertEqual(parsed_jsonc, {"url": "https://example.com//path", "n": 1})

    with tempfile.TemporaryDirectory() as tmp:
      bad_timeout_cfg = _write_minimal_repo(
        Path(tmp),
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
timeout_minutes = 0
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "timeout_minutes must be a positive integer"):
        config.load_config(bad_timeout_cfg, Path(tmp))

  def test_justfile_check_orders_offline_deny_after_embed_and_tests(self) -> None:
    _, deps, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
    check_deps = deps["check"]
    self.assertIn("check-tests", check_deps)
    self.assertIn("check-embed", check_deps)
    self.assertIn("check-deny", check_deps)
    self.assertLess(check_deps.index("check-tests"), check_deps.index("check-deny"))
    self.assertLess(check_deps.index("check-embed"), check_deps.index("check-deny"))

  def test_python_test_suites_and_hooks_json_scripts_are_wired(self) -> None:
    recipes, _, _ = _extract_just_recipes(_dump_justfile(config.REPO_ROOT / "justfile"))
    self.assertEqual(recipes["check-tests-python"], ("uv run --locked pytest",))

    pyproject = tomllib.loads((config.REPO_ROOT / "pyproject.toml").read_text(encoding="utf-8"))
    pytest_opts = cast("dict[str, object]", cast("dict[str, object]", pyproject["tool"])["pytest"])["ini_options"]
    testpaths = [Path(entry) for entry in cast("list[str]", cast("dict[str, object]", pytest_opts)["testpaths"])]
    self.assertTrue(testpaths)

    for scan_dir in ("tools", ".agents"):
      for pattern in ("test_*.py", "*_test.py"):
        for test_file in sorted((config.REPO_ROOT / scan_dir).rglob(pattern)):
          rel_test = test_file.relative_to(config.REPO_ROOT)
          self.assertTrue(
            any(rel_test.is_relative_to(root) for root in testpaths),
            f"Python test '{rel_test.as_posix()}' is not covered by pyproject.toml testpaths",
          )

    hooks_path = config.REPO_ROOT / ".agents" / "hooks.json"
    if hooks_path.is_file():
      py_scripts = _collect_hook_python_scripts(json.loads(hooks_path.read_text(encoding="utf-8")))
      self.assertTrue(py_scripts, "Expected at least one Python hook script in .agents/hooks.json")
      for rel_script in py_scripts:
        self.assertTrue(
          (hooks_path.parent / rel_script).is_file(),
          f"Missing hook script target '.agents/{rel_script}' referenced in .agents/hooks.json",
        )

  def test_clean_helper_preserves_repo_lint_target_and_self_deletes_active_venv(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      tsbuild = root / "fractal-explorer-ui" / "tsconfig.tsbuildinfo"
      tsbuild.parent.mkdir(parents=True)
      tsbuild.write_text("{}", encoding="utf-8")
      repo_lint_bin = root / "tools" / "repo-lint" / "target" / "release" / "repo-lint"
      repo_lint_bin.parent.mkdir(parents=True)
      repo_lint_bin.write_text("bin", encoding="utf-8")

      self.assertEqual(clean.run_cli([]), 2)
      self.assertEqual(clean.run_cli(["build", "--repo-root", str(root)]), 0)
      self.assertFalse(tsbuild.exists())
      self.assertTrue(repo_lint_bin.exists())

      venv_dir = root / ".venv"
      venv.EnvBuilder(with_pip=False).create(venv_dir)
      venv_py = venv_dir / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
      env = dict(os.environ, PYTHONPATH=str(config.REPO_ROOT))
      res = subprocess.run(  # noqa: S603
        [str(venv_py), "-m", "tools.ci.clean", "all", "--repo-root", str(root)],
        cwd=config.REPO_ROOT,
        env=env,
        check=False,
        capture_output=True,
        text=True,
      )
      self.assertEqual(res.returncode, 0, res.stderr)
      self.assertFalse(venv_dir.exists())
      self.assertFalse(repo_lint_bin.exists())
