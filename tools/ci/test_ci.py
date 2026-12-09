"""Unit tests for the declarative CI compiler, change detector, gate, and AGENTS.md check."""

import io
import json
import os
import re
import shlex
import tempfile
import tomllib
import unittest
from pathlib import Path
from typing import cast
from unittest.mock import patch

from tools.ci import agents_md, config, detect, gate, generator


COMPOSITE_JOB_TARGETS: dict[str, tuple[str, ...]] = {
  "build-release": ("build-ui", "check-embed", "build-server-release"),
}

MAKEFILE_VAR_RE = re.compile(r"\$\(([A-Za-z0-9_]+)\)")
MAKE_COND_RE = re.compile(r"^(ifeq|ifneq)\s*\(([^,]*),(.*)\)$")
NIGHTLY_PIN_RE = re.compile(r"^nightly-\d{4}-\d{2}-\d{2}$")
CARGO_LOCKED_CMD_RE = re.compile(
  r"^(?:cargo\s+(?:\+\S+\s+)?(?:build|clippy|doc|fetch|install|miri\s+test|test)|cargo-deny(?:\s+--\S+)*\s+check)\b"
)
JSONC_TOKEN_RE = re.compile(r'"(?:\\.|[^"\\])*"|//[^\r\n]*')
USES_LINE_RE = re.compile(r"^\s*(?:-\s*)?uses:\s*([^\s#]+)")
PINNED_ACTION_RE = re.compile(r"^[^/]+/[^@]+@[0-9a-f]{40}$")
IGNORED_SCAN_DIRS = frozenset({".git", ".venv", "node_modules", "target"})


def _expand_makefile_vars(expr: str, variables: dict[str, str], *, default_empty: bool = False) -> str:
  expanded = expr
  while True:
    updated = MAKEFILE_VAR_RE.sub(
      lambda m: variables.get(m.group(1), "" if default_empty else m.group(0)),
      expanded,
    )
    if updated == expanded:
      break
    expanded = updated
  return expanded.strip()


def _eval_make_cond(expr: str, variables: dict[str, str]) -> bool:
  match = MAKE_COND_RE.match(expr)
  if match is None:
    msg = f"Unsupported Makefile conditional: {expr}"
    raise ValueError(msg)
  directive, lhs_raw, rhs_raw = match.groups()
  lhs = _expand_makefile_vars(lhs_raw.strip(), variables, default_empty=True)
  rhs = _expand_makefile_vars(rhs_raw.strip(), variables, default_empty=True)
  return lhs == rhs if directive == "ifeq" else lhs != rhs


def _step_make_cond_stack(
  stripped: str,
  variables: dict[str, str],
  stack: list[tuple[bool, bool]],
) -> bool:
  if stripped.startswith(("ifeq", "ifneq")):
    parent_active = all(active for active, _ in stack)
    matched = parent_active and _eval_make_cond(stripped, variables)
    stack.append((matched, matched))
    return True
  if stripped == "else" or stripped.startswith("else "):
    _, already_matched = stack.pop()
    parent_active = all(active for active, _ in stack)
    rest = stripped[4:].strip()
    matched = parent_active and not already_matched and (not rest or _eval_make_cond(rest, variables))
    stack.append((matched, already_matched or matched))
    return True
  if stripped == "endif":
    stack.pop()
    return True
  return False


def _parse_makefile_recipes(
  makefile_text: str,
  env: dict[str, str] | None = None,
) -> dict[str, tuple[str, ...]]:
  joined = re.sub(r"[ \t]*\\\n[ \t]*", " ", makefile_text)
  variables: dict[str, str] = dict(env or {})
  recipes: dict[str, list[str]] = {}
  cond_stack: list[tuple[bool, bool]] = []
  current_target: str | None = None

  for raw_line in joined.splitlines():
    stripped = raw_line.strip()
    if not stripped or stripped.startswith("#"):
      continue
    if _step_make_cond_stack(stripped, variables, cond_stack):
      current_target = None
      continue
    if not all(active for active, _ in cond_stack):
      continue
    if raw_line.startswith("\t") and current_target is not None:
      recipes[current_target].append(stripped)
      continue
    current_target = None
    if ":=" in stripped:
      key, val = stripped.split(":=", 1)
      variables[key.strip()] = val.strip()
    elif ":" in stripped and not stripped.startswith("."):
      target_name = stripped.split(":", 1)[0].strip()
      recipes[target_name] = []
      current_target = target_name

  return {target: tuple(_expand_makefile_vars(cmd, variables) for cmd in cmds) for target, cmds in recipes.items()}


def _parse_makefile_prerequisites(makefile_text: str) -> dict[str, tuple[str, ...]]:
  joined = re.sub(r"[ \t]*\\\n[ \t]*", " ", makefile_text)
  prereqs: dict[str, tuple[str, ...]] = {}
  for raw_line in joined.splitlines():
    stripped = raw_line.strip()
    if not stripped or stripped.startswith(("#", ".")) or raw_line.startswith("\t") or ":=" in stripped:
      continue
    if ":" in stripped:
      target_name, rhs = stripped.split(":", 1)
      normal_rhs = rhs.split("|", 1)[0]
      prereqs[target_name.strip()] = tuple(tok for tok in normal_rhs.split() if tok)
  return prereqs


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


def _extract_discover_roots(commands: tuple[str, ...]) -> list[Path]:
  roots: list[Path] = []
  for cmd in commands:
    tokens = shlex.split(cmd)
    roots.extend(Path(tokens[idx + 1]) for idx, tok in enumerate(tokens[:-1]) if tok == "-s")
  return roots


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


MINIMAL_TOML_HEADER = """
name = "Test CI"
always_trigger_paths = [".github/ci.toml", ".github/workflows/ci.yaml"]

[env]
NODE_VERSION = "26"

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
  def test_live_ci_config_workflow_sync_and_makefile_command_parity(self) -> None:
    live_cfg = config.load_config()
    self.assertIsNone(generator.check_or_write_workflow(check_only=True))
    self.assertIsNone(agents_md.check_agents_md())

    rendered_yaml = generator.render_workflow(live_cfg)
    self.assertNotIn("\n  push:\n", rendered_yaml)
    self.assertIn("fetch-depth: ${{ github.event_name != 'pull_request' && 1 || 0 }}", rendered_yaml)
    self.assertIn("defaults:\n  run:\n    shell: bash\n", rendered_yaml)
    self.assertIn("  ci-gate:\n", rendered_yaml)
    self.assertIn("\n    if: always()\n    steps:\n      - name: 🛒 Checkout repo\n", rendered_yaml)
    build_release_job = next(job for job in live_cfg.jobs if job.id == "build-release")
    self.assertTrue(build_release_job.os_matrix)

    makefile_text = (config.REPO_ROOT / "Makefile").read_text(encoding="utf-8")
    ci_recipes = _parse_makefile_recipes(
      makefile_text,
      env={"CI": "true"},
    )
    # Normalize CI runner PATH binaries (python, venv tools, cargo-deny).
    ci_normalized = {
      target: tuple(
        cmd.replace("python3 ", "python ").replace(".venv/bin/", "").replace(".cargo-tools/bin/", "") for cmd in cmds
      )
      for target, cmds in ci_recipes.items()
    }
    for job in live_cfg.jobs:
      targets = COMPOSITE_JOB_TARGETS.get(job.id, (job.id,))
      expected_run = tuple(cmd for target in targets for cmd in ci_normalized[target])
      self.assertEqual(job.run, expected_run, f"Makefile command drift for CI job '{job.id}'")

    local_recipes = _parse_makefile_recipes(makefile_text)
    self.assertEqual(local_recipes["check-spelling"], ('npx cspell "**" --no-progress',))
    self.assertEqual(local_recipes["check-lint-css"], ('npx stylelint "**/*.css" --ignore-path .gitignore',))
    self.assertEqual(local_recipes["check-deny"], (".cargo-tools/bin/cargo-deny --locked --offline check",))
    self.assertFalse(any(cmd.endswith(" -v") for cmd in local_recipes["check-tests-python"]))

    verbose_recipes = _parse_makefile_recipes(makefile_text, env={"VERBOSE": "1"})
    self.assertEqual(verbose_recipes["check-spelling"], ('npx cspell "**" --verbose',))
    self.assertEqual(
      verbose_recipes["check-lint-css"],
      ('npx stylelint "**/*.css" --ignore-path .gitignore --formatter verbose',),
    )
    self.assertTrue(all(cmd.endswith(" -v") for cmd in verbose_recipes["check-tests-python"]))

    windows_recipes = _parse_makefile_recipes(makefile_text, env={"OS": "Windows_NT"})
    self.assertEqual(windows_recipes["check-ci"], ("python -m tools.ci.generator --check",))
    self.assertTrue(windows_recipes["check-lint-python"][0].startswith(".venv/Scripts/ruff.exe "))
    self.assertEqual(windows_recipes["$(NODE_DEPENDENCIES_SENTINEL)"][0], "npm install --package-lock=false")

  def test_htmlvalidateignore_matches_gitignore(self) -> None:
    gitignore = _non_comment_ignore_lines(config.REPO_ROOT / ".gitignore")
    htmlvalidateignore = _non_comment_ignore_lines(config.REPO_ROOT / ".htmlvalidateignore")
    self.assertEqual(htmlvalidateignore, gitignore)

  def test_nightly_toolchain_pin_and_locked_commands(self) -> None:
    live_cfg = config.load_config()
    ci_nightly = live_cfg.env["RUST_NIGHTLY_TOOLCHAIN"]
    self.assertRegex(ci_nightly, NIGHTLY_PIN_RE)

    makefile_text = (config.REPO_ROOT / "Makefile").read_text(encoding="utf-8")
    self.assertIn(f"RUST_NIGHTLY_TOOLCHAIN := {ci_nightly}\n", makefile_text)
    self.assertIn("NPM_INSTALL := npm ci\n", makefile_text)

    vscode_settings = _load_jsonc_object(config.REPO_ROOT / ".vscode" / "settings.json")
    self.assertEqual(vscode_settings["rust-analyzer.rustfmt.extraArgs"], [f"+{ci_nightly}"])

    ci_recipes = _parse_makefile_recipes(makefile_text, env={"CI": "true"})
    self.assertEqual(ci_recipes["$(NODE_DEPENDENCIES_SENTINEL)"][0], "npm ci")
    for target, cmds in ci_recipes.items():
      for cmd in cmds:
        norm = cmd.replace(".cargo-tools/bin/", "")
        if CARGO_LOCKED_CMD_RE.match(norm):
          self.assertIn("--locked", norm, f"Missing --locked in Makefile target '{target}': {cmd}")

    for job in live_cfg.jobs:
      for cmd in job.run:
        if CARGO_LOCKED_CMD_RE.match(cmd):
          self.assertIn("--locked", cmd, f"Missing --locked in CI job '{job.id}': {cmd}")

  def test_ci_and_makefile_cover_all_workspace_crates_and_tsconfigs(self) -> None:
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

    makefile_text = (config.REPO_ROOT / "Makefile").read_text(encoding="utf-8")
    ci_recipes = _parse_makefile_recipes(makefile_text, env={"CI": "true"})
    tsc_tokens = shlex.split(ci_recipes["check-types-ts"][0])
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
        self.assertIn(rel_cfg, covered_tsconfigs, f"TS config '{rel_cfg}' is not built by Makefile check-types-ts")

  def test_config_rejects_cycles_unknown_deps_unused_items_and_missing_paths(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      cycle_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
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
      )
      with self.assertRaisesRegex(ValueError, "Cycle detected"):
        config.load_config(cycle_cfg, root)

      unused_group_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["src/**"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "Unused path_groups"):
        config.load_config(unused_group_cfg, root)

      unused_tc_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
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
      )
      with self.assertRaisesRegex(ValueError, "Unused toolchains"):
        config.load_config(unused_tc_cfg, root)

      missing_action_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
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
      )
      with self.assertRaisesRegex(ValueError, "missing-action"):
        config.load_config(missing_action_cfg, root)

      legacy_local_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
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
      )
      with self.assertRaisesRegex(ValueError, "self-repository syntax"):
        config.load_config(legacy_local_cfg, root)

      missing_file_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["@node", "does-not-exist.json"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "does not exist"):
        config.load_config(missing_file_cfg, root)

      unknown_dep_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
needs = ["missing-job"]
paths = ["@node"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "depends on unknown job"):
        config.load_config(unknown_dep_cfg, root)

      unsupported_glob_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["@node", "src/*.{ts,js}"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "Unsupported glob syntax"):
        config.load_config(unsupported_glob_cfg, root)

      non_canonical_cfg = _write_minimal_repo(
        root,
        MINIMAL_TOML_HEADER
        + """
[[jobs]]
id = "a"
emoji = "🅰️"
toolchains = ["node"]
paths = ["./package.json"]
step_name = "Run A"
run = ["echo a"]
""",
      )
      with self.assertRaisesRegex(ValueError, "Non-canonical CI path"):
        config.load_config(non_canonical_cfg, root)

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

    makefile_text = (config.REPO_ROOT / "Makefile").read_text(encoding="utf-8")
    deny_tc = next(
      tc for job in live_cfg.jobs for tc in job.toolchains if tc.with_args.get("tool", "").startswith("cargo-deny@")
    )
    deny_version = deny_tc.with_args["tool"].removeprefix("cargo-deny@")
    self.assertIn(f"CARGO_DENY_VERSION := {deny_version}\n", makefile_text)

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

  def test_makefile_check_orders_offline_deny_after_embed_and_tests(self) -> None:
    makefile_text = (config.REPO_ROOT / "Makefile").read_text(encoding="utf-8")
    prereqs = _parse_makefile_prerequisites(makefile_text)
    check_prereqs = prereqs["check"]
    self.assertIn("check-tests", check_prereqs)
    self.assertIn("check-embed", check_prereqs)
    self.assertIn("check-deny", check_prereqs)
    self.assertLess(check_prereqs.index("check-tests"), check_prereqs.index("check-deny"))
    self.assertLess(check_prereqs.index("check-embed"), check_prereqs.index("check-deny"))

  def test_python_test_suites_and_hooks_json_scripts_are_wired(self) -> None:
    makefile_text = (config.REPO_ROOT / "Makefile").read_text(encoding="utf-8")
    ci_recipes = _parse_makefile_recipes(makefile_text, env={"CI": "true"})
    discover_roots = _extract_discover_roots(ci_recipes["check-tests-python"])
    self.assertTrue(discover_roots, "Expected unittest discover -s roots in check-tests-python")

    for scan_dir in ("tools", ".agents"):
      for test_file in sorted((config.REPO_ROOT / scan_dir).rglob("test_*.py")):
        rel_test = test_file.relative_to(config.REPO_ROOT)
        self.assertTrue(
          any(rel_test.is_relative_to(root) for root in discover_roots),
          f"Python test '{rel_test.as_posix()}' is not covered by Makefile/.github/ci.toml check-tests-python",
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
