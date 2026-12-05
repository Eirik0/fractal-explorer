"""Unit tests for the declarative CI compiler, change detector, gate, AGENTS.md check, and release helpers."""

import hashlib
import io
import json
import os
import re
import subprocess
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from tools.ci import agents_md, config, detect, gate, generator, release


COMPOSITE_JOB_TARGETS: dict[str, tuple[str, ...]] = {
  "build-release": ("build-ui", "check-embed", "build-server-release"),
}

MAKEFILE_VAR_RE = re.compile(r"\$\(([A-Za-z0-9_]+)\)")
MAKE_COND_RE = re.compile(r"^(ifeq|ifneq)\s*\(([^,]*),(.*)\)$")
NIGHTLY_PIN_RE = re.compile(r"^nightly-\d{4}-\d{2}-\d{2}$")
CARGO_LOCKED_CMD_RE = re.compile(r"^(?:cargo\s+(?:build|clippy|fetch|install|test)|cargo-deny(?:\s+--\S+)*\s+check)\b")
USES_LINE_RE = re.compile(r"^\s*(?:-\s*)?uses:\s*([^\s#]+)")
PINNED_ACTION_RE = re.compile(r"^[^/]+/[^@]+@[0-9a-f]{40}$")


def _isolated_git_env() -> dict[str, str]:
  env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
  env["GIT_CONFIG_NOSYSTEM"] = "1"
  env["GIT_CONFIG_GLOBAL"] = os.devnull
  return env


def _run_test_git(repo: Path, *args: str) -> str:
  result = subprocess.run(  # noqa: S603
    ["git", *args],  # noqa: S607
    cwd=repo,
    env=_isolated_git_env(),
    check=True,
    capture_output=True,
    text=True,
    encoding="utf-8",
  )
  return result.stdout.strip()


def _write_release_manifests(repo: Path, cargo_version: str, ui_version: str | None = None) -> None:
  (repo / "Cargo.toml").write_text(
    f'[workspace]\nmembers = []\n\n[workspace.package]\nversion = "{cargo_version}"\n',
    encoding="utf-8",
  )
  ui_dir = repo / "fractal-explorer-ui"
  ui_dir.mkdir(parents=True, exist_ok=True)
  effective_ui = cargo_version if ui_version is None else ui_version
  (ui_dir / "package.json").write_text(f'{{"name":"fractal-explorer-ui","version":"{effective_ui}"}}\n', encoding="utf-8")


def _commit_all(repo: Path, message: str) -> None:
  _run_test_git(repo, "add", ".")
  _run_test_git(repo, "commit", "--no-gpg-sign", "-m", message)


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
  joined = re.sub(r"\\\n[ \t]*", " ", makefile_text)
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


def _non_comment_ignore_lines(path: Path) -> list[str]:
  return [
    line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip() and not line.strip().startswith("#")
  ]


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

    vscode_raw = (config.REPO_ROOT / ".vscode" / "settings.json").read_text(encoding="utf-8")
    vscode_no_comments = "\n".join(line for line in vscode_raw.splitlines() if not line.lstrip().startswith("//"))
    vscode_settings: dict[str, object] = json.loads(vscode_no_comments)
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
    push_plan = detect.evaluate_changes(live_cfg, "push", ())
    self.assertTrue(all(item.run for item in push_plan.decisions))

    infra_plan = detect.evaluate_changes(live_cfg, "pull_request", (".github/ci.toml",))
    self.assertTrue(all(item.run for item in infra_plan.decisions))

    rust_only_plan = detect.evaluate_changes(live_cfg, "pull_request", ("fractal_explorer/src/main.rs",))
    scheduled = {item.job.id for item in rust_only_plan.decisions if item.run}
    self.assertEqual(
      scheduled,
      {"check-spelling", "check-format-rust", "check-lint-rust", "check-tests-rust", "build-release"},
    )
    summary = detect.render_detection_summary(rust_only_plan)
    self.assertIn("**5 / 21**", summary)
    self.assertIn("`fractal_explorer/src/main.rs`", summary)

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

  def test_manifest_versions_and_release_workflow_invariants(self) -> None:
    major, minor = release.read_manifest_base_version()
    self.assertGreaterEqual(major, 0)
    self.assertGreaterEqual(minor, 0)

    live_cfg = config.load_config()
    workflow_text = (config.REPO_ROOT / ".github" / "workflows" / "release.yaml").read_text(encoding="utf-8")
    self.assertIn("cancel-in-progress: false", workflow_text)
    self.assertIn("defaults:\n  run:\n    shell: bash\n", workflow_text)
    self.assertIn("if: github.ref == 'refs/heads/main'", workflow_text)
    self.assertIn("fetch-depth: 0", workflow_text)
    self.assertIn("fetch-tags: true", workflow_text)
    self.assertIn("FRACTAL_EXPLORER_VERSION:", workflow_text)
    self.assertIn("cargo test --locked --features embed-assets", workflow_text)
    self.assertIn("cargo build --locked --release --features embed-assets", workflow_text)
    self.assertIn(f'NODE_VERSION: "{live_cfg.env["NODE_VERSION"]}"', workflow_text)
    self.assertIn(f'PYTHON_VERSION: "{live_cfg.env["PYTHON_VERSION"]}"', workflow_text)
    self.assertNotIn("git push", workflow_text)

    for line in workflow_text.splitlines():
      match = USES_LINE_RE.match(line)
      if match is None:
        continue
      ref = match.group(1)
      if not ref.startswith("$/"):
        self.assertRegex(ref, PINNED_ACTION_RE, f"Unpinned action reference in release.yaml: {ref}")

  def test_release_version_planning_first_parent_and_minor_reset(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _run_test_git(repo, "init", "-b", "main")
      _run_test_git(repo, "config", "user.name", "Test")
      _run_test_git(repo, "config", "user.email", "test@example.com")

      _write_release_manifests(repo, "0.1.0")
      _commit_all(repo, "initial")
      (repo / "README.md").write_text("hello\n", encoding="utf-8")
      _commit_all(repo, "second")

      with patch.dict(os.environ, _isolated_git_env(), clear=True):
        # First release with zero tags counts first-parent commits from root.
        first_plan = release.compute_release_plan(repo)
        self.assertTrue(first_plan.should_release)
        self.assertEqual((first_plan.version, first_plan.tag, first_plan.previous_tag), ("0.1.2", "v0.1.2", None))

        _run_test_git(repo, "tag", "v0.1.2")
        skip_plan = release.compute_release_plan(repo)
        self.assertFalse(skip_plan.should_release)
        self.assertEqual(skip_plan.tag, "v0.1.2")

        # Multi-commit side branch merged with --no-ff advances PATCH by +1 (--first-parent).
        _run_test_git(repo, "switch", "-c", "feature")
        for idx in range(3):
          (repo / f"f{idx}.txt").write_text(f"{idx}\n", encoding="utf-8")
          _commit_all(repo, f"feat {idx}")
        _run_test_git(repo, "switch", "main")
        _run_test_git(repo, "merge", "--no-ff", "--no-gpg-sign", "feature", "-m", "merge feature")
        pr_plan = release.compute_release_plan(repo)
        self.assertEqual((pr_plan.version, pr_plan.commits_since_last), ("0.1.3", 1))

        # Minor bump in manifests resets PATCH to 0, then next commit increments from 0 -> 1.
        _run_test_git(repo, "tag", "v0.1.3")
        _write_release_manifests(repo, "0.2.0")
        _commit_all(repo, "bump to 0.2.0")
        minor_plan = release.compute_release_plan(repo)
        self.assertEqual((minor_plan.version, minor_plan.tag), ("0.2.0", "v0.2.0"))

        _run_test_git(repo, "tag", "v0.2.0")
        (repo / "after.txt").write_text("after\n", encoding="utf-8")
        _commit_all(repo, "after minor")
        post_minor = release.compute_release_plan(repo)
        self.assertEqual((post_minor.version, post_minor.tag), ("0.2.1", "v0.2.1"))

  def test_release_version_planning_rejects_non_ancestor_and_invalid_manifests(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      repo = Path(tmp)
      _run_test_git(repo, "init", "-b", "main")
      _run_test_git(repo, "config", "user.name", "Test")
      _run_test_git(repo, "config", "user.email", "test@example.com")

      _write_release_manifests(repo, "0.2.0")
      _commit_all(repo, "base")
      _run_test_git(repo, "tag", "v0.2.0")
      (repo / "main.txt").write_text("main\n", encoding="utf-8")
      _commit_all(repo, "main advance")

      _run_test_git(repo, "checkout", "--detach", "v0.2.0")
      (repo / "diverged.txt").write_text("div\n", encoding="utf-8")
      _commit_all(repo, "diverged")
      _run_test_git(repo, "tag", "v0.2.9")
      _run_test_git(repo, "switch", "main")

      with patch.dict(os.environ, _isolated_git_env(), clear=True):
        with self.assertRaisesRegex(ValueError, "not an ancestor"):
          release.compute_release_plan(repo)

        _run_test_git(repo, "tag", "-d", "v0.2.9")
        _write_release_manifests(repo, "0.1.0")
        with self.assertRaisesRegex(ValueError, "regressed"):
          release.compute_release_plan(repo)
        _write_release_manifests(repo, "0.2.5")
        with self.assertRaisesRegex(ValueError, "PATCH == 0"):
          release.compute_release_plan(repo)
        _write_release_manifests(repo, "0.2.0", ui_version="0.3.0")
        with self.assertRaisesRegex(ValueError, "Manifest version mismatch"):
          release.compute_release_plan(repo)

  def test_release_archive_packaging_and_sha256_checksums(self) -> None:
    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      (root / "LICENSE").write_text("MIT\n", encoding="utf-8")
      (root / "README.md").write_text("# Fractal Explorer\n", encoding="utf-8")
      linux_bin = root / "fractal_explorer"
      linux_bin.write_bytes(b"ELF-binary")
      win_bin = root / "fractal_explorer.exe"
      win_bin.write_bytes(b"MZ-binary")
      dist = root / "dist"

      tar_path = release.package_release_archive(
        binary_path=linux_bin,
        output_dir=dist,
        version="0.1.151",
        target="linux-x86_64",
        repo_root=root,
      )
      with tarfile.open(tar_path, "r:gz") as tar:
        members = {m.name: m.mode for m in tar.getmembers()}
        self.assertEqual(members["fractal_explorer-0.1.151-linux-x86_64/fractal_explorer"], 0o755)
        self.assertIn("fractal_explorer-0.1.151-linux-x86_64/LICENSE", members)
        self.assertIn("fractal_explorer-0.1.151-linux-x86_64/README.md", members)

      zip_path = release.package_release_archive(
        binary_path=win_bin,
        output_dir=dist,
        version="0.1.151",
        target="windows-x86_64",
        repo_root=root,
      )
      with zipfile.ZipFile(zip_path, "r") as zf:
        names = set(zf.namelist())
        self.assertIn("fractal_explorer-0.1.151-windows-x86_64/fractal_explorer.exe", names)
        self.assertIn("fractal_explorer-0.1.151-windows-x86_64/LICENSE", names)

      checksums = release.write_sha256_checksums(dist)
      self.assertNotIn(b"\r\n", checksums.read_bytes())
      lines = checksums.read_text(encoding="utf-8").splitlines()
      self.assertEqual(len(lines), 2)
      expected_tar_sha = hashlib.sha256(tar_path.read_bytes()).hexdigest()
      expected_zip_sha = hashlib.sha256(zip_path.read_bytes()).hexdigest()
      self.assertEqual(lines, [f"{expected_tar_sha}  {tar_path.name}", f"{expected_zip_sha}  {zip_path.name}"])

  def test_release_verify_binary_version_and_cli_entrypoints(self) -> None:
    ok_proc = subprocess.CompletedProcess(args=[], returncode=0, stdout="fractal_explorer 0.1.151\n", stderr="")
    bad_out = subprocess.CompletedProcess(args=[], returncode=0, stdout="fractal_explorer 0.1.0\n", stderr="")
    bad_code = subprocess.CompletedProcess(args=[], returncode=2, stdout="", stderr="failed")

    with patch.object(release.subprocess, "run", return_value=ok_proc):
      release.verify_binary_version(Path("fractal_explorer"), "0.1.151")
    with (
      patch.object(release.subprocess, "run", return_value=bad_out),
      self.assertRaisesRegex(RuntimeError, "Expected 'fractal_explorer 0.1.151'"),
    ):
      release.verify_binary_version(Path("fractal_explorer"), "0.1.151")
    with (
      patch.object(release.subprocess, "run", return_value=bad_code),
      self.assertRaisesRegex(RuntimeError, "exit=2"),
    ):
      release.verify_binary_version(Path("fractal_explorer"), "0.1.151")

    with tempfile.TemporaryDirectory() as tmp:
      root = Path(tmp)
      out_file = root / "output.txt"
      sum_file = root / "summary.md"
      plan = release.ReleasePlan(
        should_release=True,
        version="0.1.151",
        tag="v0.1.151",
        target_sha="a" * 40,
        previous_tag="v0.1.150",
        commits_since_last=1,
      )
      env = {"GITHUB_OUTPUT": str(out_file), "GITHUB_STEP_SUMMARY": str(sum_file)}
      with (
        patch.dict(os.environ, env, clear=False),
        patch.object(release, "compute_release_plan", return_value=plan),
        patch.object(release.sys, "argv", ["release.py", "plan"]),
        patch("sys.stdout", io.StringIO()),
      ):
        release.main()
      output_text = out_file.read_text(encoding="utf-8")
      self.assertIn("should_release=true\n", output_text)
      self.assertIn("version=0.1.151\n", output_text)
      self.assertIn("tag=v0.1.151\n", output_text)
      self.assertIn(f"target_sha={'a' * 40}\n", output_text)
      self.assertIn("Releasing `v0.1.151`", sum_file.read_text(encoding="utf-8"))

      (root / "LICENSE").write_text("MIT\n", encoding="utf-8")
      (root / "README.md").write_text("# Docs\n", encoding="utf-8")
      rel_dir = root / "target" / "release"
      rel_dir.mkdir(parents=True)
      (rel_dir / "fractal_explorer.exe").write_bytes(b"MZ")
      (rel_dir / "fractal_explorer").write_bytes(b"ELF")
      dist_dir = root / "dist"

      for target, expected_name in (
        ("windows-x86_64", "fractal_explorer.exe"),
        ("linux-x86_64", "fractal_explorer"),
      ):
        with (
          patch.object(release, "REPO_ROOT", root),
          patch.object(release, "verify_binary_version") as verify_mock,
          patch.object(release.sys, "argv", ["release.py", "package", "0.1.151", target, str(dist_dir)]),
          patch("sys.stdout", io.StringIO()),
        ):
          release.main()
        verify_mock.assert_called_once_with(rel_dir / expected_name, "0.1.151")

      with (
        patch.object(release.sys, "argv", ["release.py", "checksums", str(dist_dir)]),
        patch("sys.stdout", io.StringIO()),
      ):
        release.main()
      self.assertTrue((dist_dir / "SHA256SUMS.txt").is_file())

      with (
        patch.object(release.sys, "argv", ["release.py", "invalid"]),
        self.assertRaises(SystemExit),
      ):
        release.main()
