"""Unit tests for tools.tasks.mutants diff-scoped Tier-3 mutation audit wrapper."""

import io
import os
import subprocess
from pathlib import Path
from typing import cast

import pytest

from tools.ci import config, git_cli
from tools.tasks import mutants


def test_resolve_base_ref_defaults_env_fallback_and_rejects_unsafe_refs() -> None:
  assert mutants.resolve_base_ref(env={}) == "origin/main"
  assert mutants.resolve_base_ref(env={"GITHUB_BASE_REF": "release-1"}) == "origin/release-1"
  assert mutants.resolve_base_ref("HEAD~2", env={"GITHUB_BASE_REF": "main"}) == "HEAD~2"

  for bad in ("", "--evil", "main;rm", "a b"):
    with pytest.raises(ValueError, match="Invalid base Git ref"):
      mutants.resolve_base_ref(bad)
  with pytest.raises(ValueError, match="Invalid base Git ref"):
    mutants.resolve_base_ref(env={"GITHUB_BASE_REF": "bad;ref"})


def test_resolve_jobs_adaptive_bounds_and_override_precedence() -> None:
  assert mutants.resolve_jobs(env={}, cpu_count=1) == 1
  assert mutants.resolve_jobs(env={}, cpu_count=4) == 1
  assert mutants.resolve_jobs(env={}, cpu_count=16) == 4
  assert mutants.resolve_jobs(env={}, cpu_count=64) == 8
  assert mutants.resolve_jobs(env={"CARGO_MUTANTS_JOBS": "6"}, cpu_count=64) == 6
  assert mutants.resolve_jobs("3", env={"CARGO_MUTANTS_JOBS": "6"}, cpu_count=64) == 3

  for bad in ("0", "-2", "abc"):
    with pytest.raises(ValueError, match="Invalid --jobs value"):
      mutants.resolve_jobs(bad, env={})
  with pytest.raises(ValueError, match="Invalid CARGO_MUTANTS_JOBS value"):
    mutants.resolve_jobs(env={"CARGO_MUTANTS_JOBS": "0"})


def test_resolve_manifest_path_and_discover_workspace_manifests(tmp_path: Path) -> None:
  assert mutants.discover_workspace_manifests(tmp_path) == ("Cargo.toml",)

  (tmp_path / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/*"]\n'
    'exclude = ["tools/verifier", "tools/solo", "tools/gpu"]\n',
    encoding="utf-8",
  )
  (tmp_path / "crates" / "core").mkdir(parents=True)
  (tmp_path / "crates" / "core" / "Cargo.toml").write_text(
    '[package]\nname = "core"\nversion = "0.1.0"\n',
    encoding="utf-8",
  )
  nested_dir = tmp_path / "tools" / "verifier"
  (nested_dir / "crates" / "checker").mkdir(parents=True)
  (nested_dir / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/checker"]\n',
    encoding="utf-8",
  )
  (nested_dir / "crates" / "checker" / "Cargo.toml").write_text(
    '[package]\nname = "checker"\nversion = "0.1.0"\n',
    encoding="utf-8",
  )
  # Standalone excluded crate audited by a mutants job must not climb into excluding root Cargo.toml
  solo_dir = tmp_path / "tools" / "solo"
  solo_dir.mkdir(parents=True)
  (solo_dir / "Cargo.toml").write_text(
    '[package]\nname = "solo"\nversion = "0.1.0"\n',
    encoding="utf-8",
  )
  # Non-mutated excluded crate declared in project.toml must stay excluded from mutants discovery.
  gpu_dir = tmp_path / "tools" / "gpu"
  gpu_dir.mkdir(parents=True)
  (gpu_dir / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["."]\n[package]\nname = "gpu"\nversion = "0.1.0"\n',
    encoding="utf-8",
  )
  (tmp_path / "project.toml").write_text(
    "\n".join(
      [
        '[[targets]]\nid = "core"\ncargo_manifest = "crates/core/Cargo.toml"',
        '[[targets]]\nid = "checker"\ncargo_manifest = "tools/verifier/crates/checker/Cargo.toml"',
        '[[targets]]\nid = "solo"\ncargo_manifest = "tools/solo/Cargo.toml"',
        '[[targets]]\nid = "gpu"\ncargo_manifest = "tools/gpu/Cargo.toml"',
      ]
    )
    + "\n",
    encoding="utf-8",
  )
  (tmp_path / ".github").mkdir(parents=True)
  (tmp_path / ".github" / "ci.toml").write_text(
    "\n".join(
      [
        '[[jobs]]\nid = "check-tests"\ntier = "check"\ntargets = ["gpu"]',
        '[[jobs]]\nid = "check-mutants"\ntier = "mutants"\ntargets = ["core"]',
        '[[jobs]]\nid = "check-mutants-s0"\ntier = "mutants"\ntargets = ["checker", "solo"]',
      ]
    )
    + "\n",
    encoding="utf-8",
  )

  assert mutants.discover_workspace_manifests(tmp_path) == (
    "Cargo.toml",
    "tools/solo/Cargo.toml",
    "tools/verifier/Cargo.toml",
  )
  assert mutants.resolve_manifest_path(tmp_path, "./Cargo.toml") == "Cargo.toml"
  assert (
    mutants.resolve_manifest_path(tmp_path, "tools/verifier/Cargo.toml")
    == "tools/verifier/Cargo.toml"
  )
  assert (
    mutants.resolve_manifest_path(tmp_path, r"tools\verifier\Cargo.toml")
    == "tools/verifier/Cargo.toml"
  )

  for bad in (
    "",
    "--flag",
    "/etc/Cargo.toml",
    r"\abs\Cargo.toml",
    r"C:\repo\Cargo.toml",
    "C:Cargo.toml",
    "../Cargo.toml",
    "tools/../tools/verifier/Cargo.toml",
    "tools/verifier",
    "tools/missing/Cargo.toml",
  ):
    with pytest.raises(ValueError, match=r"(Invalid manifest path|does not exist)"):
      mutants.resolve_manifest_path(tmp_path, bad)

  (tmp_path / "project.toml").write_text(
    '[[targets]]\nid = "core"\ncargo_manifest = "crates/missing/Cargo.toml"\n',
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match="does not exist"):
    mutants.discover_workspace_manifests(tmp_path)


def test_cli_skips_empty_rust_diff_and_reports_usage_or_missing_binary(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  error = io.StringIO()
  assert mutants.run_cli(["--unknown"], repo_root=tmp_path, error_stream=error) == 2
  assert "Usage:" in error.getvalue()

  bad_jobs_error = io.StringIO()
  assert mutants.run_cli(["--jobs", "0"], repo_root=tmp_path, error_stream=bad_jobs_error) == 1
  assert "Invalid --jobs value" in bad_jobs_error.getvalue()

  bad_manifest_error = io.StringIO()
  assert (
    mutants.run_cli(
      ["--manifest-path", "../Cargo.toml"], repo_root=tmp_path, error_stream=bad_manifest_error
    )
    == 1
  )
  assert "parent traversal" in bad_manifest_error.getvalue()

  def fake_empty_diff(_repo: Path, _base: str, *, manifest_path: str = "Cargo.toml") -> str:
    _ = manifest_path
    return ""

  monkeypatch.setattr(mutants, "collect_rust_diff", fake_empty_diff)
  out = io.StringIO()
  assert mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, out_stream=out) == 0
  assert "no workspace Rust diff" in out.getvalue()

  def fake_non_empty_diff(_repo: Path, _base: str, *, manifest_path: str = "Cargo.toml") -> str:
    _ = manifest_path
    return "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n"

  def fake_missing_exe(name: str, **_kwargs: object) -> str:
    if name == "cargo-mutants":
      message = "missing cargo-mutants"
      raise FileNotFoundError(message)
    return "/usr/bin/cargo"

  monkeypatch.setattr(mutants, "collect_rust_diff", fake_non_empty_diff)
  monkeypatch.setattr(git_cli, "resolve_executable", fake_missing_exe)
  missing_error = io.StringIO()
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, error_stream=missing_error) == 1
  )
  assert "Install cargo-mutants locally" in missing_error.getvalue()
  assert "--version" not in missing_error.getvalue()

  ci_dir = tmp_path / ".github"
  ci_dir.mkdir(parents=True, exist_ok=True)
  (ci_dir / "ci.toml").write_text(
    '[toolchains.cargo-mutants]\nwith = { tool = "cargo-mutants@27.1.0" }\n',
    encoding="utf-8",
  )
  pinned_missing_error = io.StringIO()
  assert (
    mutants.run_cli(
      ["--base", "origin/main"], repo_root=tmp_path, error_stream=pinned_missing_error
    )
    == 1
  )
  assert "cargo install --locked cargo-mutants --version 27.1.0" in pinned_missing_error.getvalue()

  def fake_missing_cargo(name: str, **_kwargs: object) -> str:
    message = f"Required executable '{name}' was not found in absolute PATH directories"
    raise FileNotFoundError(message)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_missing_cargo)
  missing_cargo_error = io.StringIO()
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, error_stream=missing_cargo_error)
    == 1
  )
  assert "Install cargo-mutants locally" not in missing_cargo_error.getvalue()


def test_collect_rust_diff_and_run_cargo_mutants_pass_temp_diff_and_map_exit_codes(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  git_calls: list[tuple[str, ...]] = []

  def fake_git_output(_repo: Path, *args: str) -> str:
    git_calls.append(args)
    if args[0] == "merge-base":
      return "abc123\n"
    return "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n+pub fn x() {}\n"

  (tmp_path / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/core", "crates/engine"]\n',
    encoding="utf-8",
  )
  cargo_dir = tmp_path / ".cargo"
  cargo_dir.mkdir(parents=True)
  (cargo_dir / "mutants.toml").write_text('output = "target/mutants.out"\n', encoding="utf-8")
  monkeypatch.setattr(git_cli, "git_check_output", fake_git_output)
  diff_text = mutants.collect_rust_diff(tmp_path, "origin/main")
  assert "+pub fn x() {}" in diff_text
  assert git_calls == [
    ("merge-base", "--end-of-options", "origin/main", "HEAD"),
    (
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--src-prefix=a/",
      "--dst-prefix=b/",
      "--end-of-options",
      "abc123",
      "--",
      ":(glob)crates/core/**/*.rs",
      ":(glob)crates/engine/**/*.rs",
    ),
  ]

  captured_commands: list[list[str]] = []
  captured_working_dirs: list[Path] = []
  captured_diffs: list[str] = []
  next_exit = 0

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
    assert (tmp_path / "target" / "mutants.out").is_dir()
    captured_commands.append(command)
    cwd_value = kwargs["cwd"]
    assert isinstance(cwd_value, Path)
    captured_working_dirs.append(cwd_value)
    diff_file = Path(command[command.index("--in-diff") + 1])
    raw_bytes = diff_file.read_bytes()
    assert b"\r\n" not in raw_bytes
    captured_diffs.append(raw_bytes.decode("utf-8"))
    return subprocess.CompletedProcess(command, next_exit)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)

  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=4) == 0
  assert captured_commands[0][:3] == ["/opt/bin/cargo", "mutants", "--in-diff"]
  assert captured_commands[0][4:] == ["-j", "4", "--jobserver=true"]
  assert captured_working_dirs == [tmp_path]
  assert captured_diffs == [diff_text]

  # Root nextest config emits --fail-fast without duplicating root --config-file.
  (cargo_dir / "mutants.toml").write_text(
    'output = "target/mutants.out"\ntest_tool = "nextest"\n',
    encoding="utf-8",
  )
  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=4) == 0
  assert captured_commands[1][4:] == [
    "-j",
    "4",
    "--jobserver=true",
    "--cargo-test-arg=--fail-fast",
  ]

  next_exit = 2
  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=2) == 2


def test_nested_manifest_scopes_relative_diff_cwd_and_workspace_output_dir(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  nested_root = tmp_path / "tools" / "verifier"
  (nested_root / ".cargo").mkdir(parents=True)
  (nested_root / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/core", "crates/cli"]\n',
    encoding="utf-8",
  )
  (nested_root / ".cargo" / "mutants.toml").write_text(
    'output = "target/mutants.out"\ntest_tool = "nextest"\n',
    encoding="utf-8",
  )
  (tmp_path / ".config").mkdir(parents=True)
  root_nextest = tmp_path / ".config" / "nextest.toml"
  root_nextest.write_text("[profile.default]\nfail-fast = false\n", encoding="utf-8")
  ci_dir = tmp_path / ".github"
  ci_dir.mkdir(parents=True)
  (ci_dir / "ci.toml").write_text(
    '[toolchains.cargo-mutants]\nwith = { tool = "cargo-mutants@27.1.0" }\n',
    encoding="utf-8",
  )

  git_calls: list[tuple[str, ...]] = []

  def fake_git_output(_repo: Path, *args: str) -> str:
    git_calls.append(args)
    if args[0] == "merge-base":
      return "def456\n"
    return "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n+pub fn y() {}\n"

  monkeypatch.setattr(git_cli, "git_check_output", fake_git_output)
  nested_manifest = "tools/verifier/Cargo.toml"
  diff_text = mutants.collect_rust_diff(tmp_path, "origin/main", manifest_path=nested_manifest)
  assert git_calls == [
    ("merge-base", "--end-of-options", "origin/main", "HEAD"),
    (
      "diff",
      "--no-color",
      "--no-ext-diff",
      "--src-prefix=a/",
      "--dst-prefix=b/",
      "--relative=tools/verifier",
      "--end-of-options",
      "def456",
      "--",
      ":(glob)tools/verifier/crates/core/**/*.rs",
      ":(glob)tools/verifier/crates/cli/**/*.rs",
    ),
  ]

  invocations: list[tuple[list[str], Path, object]] = []

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
    cwd_value = kwargs["cwd"]
    assert isinstance(cwd_value, Path)
    invocations.append((command, cwd_value, kwargs.get("env")))
    if "--version" in command:
      return subprocess.CompletedProcess(command, 0, stdout="cargo-mutants 27.1.0\n", stderr="")
    assert (nested_root / "target" / "mutants.out").is_dir()
    assert not (tmp_path / "target" / "mutants.out").exists()
    return subprocess.CompletedProcess(command, 0)

  monkeypatch.setenv("GIT_DIR", str(tmp_path / "dirty.git"))
  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)

  assert (
    mutants.run_cargo_mutants(
      tmp_path,
      diff_text,
      manifest_path=nested_manifest,
      jobs=2,
    )
    == 0
  )
  assert invocations[0][:2] == (["/opt/bin/cargo", "mutants", "--version"], tmp_path)
  assert invocations[1][1] == nested_root
  assert invocations[1][0][-3:] == [
    "--cargo-test-arg=--config-file",
    f"--cargo-test-arg={root_nextest.resolve()}",
    "--cargo-test-arg=--fail-fast",
  ]
  raw_env = invocations[1][2]
  assert isinstance(raw_env, dict)
  mutants_env = cast("dict[str, str]", raw_env)
  assert "GIT_DIR" not in mutants_env
  assert mutants_env["GIT_CONFIG_NOSYSTEM"] == "1"
  assert mutants_env["GIT_CONFIG_GLOBAL"] == os.devnull

  # Sub-workspace with its own nextest.toml still receives --fail-fast without --config-file.
  (nested_root / ".config").mkdir(parents=True)
  (nested_root / ".config" / "nextest.toml").write_text("[profile.default]\n", encoding="utf-8")
  assert (
    mutants.run_cargo_mutants(
      tmp_path,
      diff_text,
      manifest_path=nested_manifest,
      jobs=2,
    )
    == 0
  )
  assert invocations[3][0][4:] == [
    "-j",
    "2",
    "--jobserver=true",
    "--cargo-test-arg=--fail-fast",
  ]


def test_in_place_mode_omits_jobs_strips_env_and_rejects_parallel_jobs(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  (tmp_path / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/core"]\n', encoding="utf-8")
  (tmp_path / ".cargo").mkdir(parents=True)
  (tmp_path / ".cargo" / "mutants.toml").write_text('test_tool = "nextest"\n', encoding="utf-8")

  invocations: list[tuple[list[str], object]] = []

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
    invocations.append((command, kwargs.get("env")))
    return subprocess.CompletedProcess(command, 0)

  monkeypatch.setenv("CARGO_MUTANTS_JOBS", "4")
  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)

  diff_text = "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n+pub fn z() {}\n"
  assert mutants.run_cargo_mutants(tmp_path, diff_text, in_place=True) == 0
  assert invocations[0][0][4:] == [
    "--in-place",
    "--jobserver=true",
    "--cargo-test-arg=--fail-fast",
  ]
  assert "-j" not in invocations[0][0]
  raw_env = invocations[0][1]
  assert isinstance(raw_env, dict)
  assert "CARGO_MUTANTS_JOBS" not in cast("dict[str, str]", raw_env)

  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=1, in_place=True) == 0
  assert invocations[1][0][4:] == [
    "--in-place",
    "--jobserver=true",
    "--cargo-test-arg=--fail-fast",
  ]

  with pytest.raises(ValueError, match="--in-place cannot be combined with jobs > 1"):
    mutants.run_cargo_mutants(tmp_path, diff_text, jobs=2, in_place=True)

  def fake_diff(_repo: Path, _base: str, *, manifest_path: str = "Cargo.toml") -> str:
    _ = manifest_path
    return diff_text

  monkeypatch.setattr(mutants, "collect_rust_diff", fake_diff)
  conflict_error = io.StringIO()
  assert (
    mutants.run_cli(
      ["--in-place", "--jobs", "2"],
      repo_root=tmp_path,
      error_stream=conflict_error,
    )
    == 2
  )
  assert "--in-place cannot be combined with --jobs > 1" in conflict_error.getvalue()

  assert (
    mutants.run_cli(
      ["--in-place", "--jobs", "1"],
      repo_root=tmp_path,
      out_stream=io.StringIO(),
    )
    == 0
  )
  assert (
    mutants.run_cli(
      ["--in-place"],
      repo_root=tmp_path,
      out_stream=io.StringIO(),
    )
    == 0
  )


def test_run_cargo_mutants_blocks_rooted_and_traversal_output_dirs(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  workspace = tmp_path / "tools" / "rooted"
  (workspace / ".cargo").mkdir(parents=True)
  (workspace / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/a"]\n',
    encoding="utf-8",
  )
  invoked_commands: list[list[str]] = []

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(command: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    invoked_commands.append(command)
    return subprocess.CompletedProcess(command, 0)

  mkdir_calls: list[Path] = []

  def spy_mkdir(self: Path, *_args: object, **_kwargs: object) -> None:
    mkdir_calls.append(self)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)
  monkeypatch.setattr(Path, "mkdir", spy_mkdir)

  diff_text = "diff --git a/crates/a/src/lib.rs b/crates/a/src/lib.rs\n"
  for bad_output in (
    "/escaped_mutants_out",
    r"\escaped_mutants_out",
    r"C:\escaped_mutants_out",
    "../escaped_mutants_out",
  ):
    escaped_toml = bad_output.replace("\\", "\\\\")
    (workspace / ".cargo" / "mutants.toml").write_text(
      f'output = "{escaped_toml}"\n',
      encoding="utf-8",
    )
    assert (
      mutants.run_cargo_mutants(
        tmp_path,
        diff_text,
        manifest_path="tools/rooted/Cargo.toml",
        jobs=2,
      )
      == 0
    )
  assert mkdir_calls == []
  assert all("--cargo-test-arg=--config-file" not in command for command in invoked_commands)


def test_collect_rust_diff_real_git_relative_paths_for_nested_workspace(tmp_path: Path) -> None:
  def run_git(*args: str) -> None:
    completed = git_cli.run_git(tmp_path, *args)
    assert completed.returncode == 0, completed.stderr

  run_git("init", "--template=", "-b", "main")
  (tmp_path / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/root_pkg"]\nexclude = ["tools/sub"]\n',
    encoding="utf-8",
  )
  (tmp_path / "crates" / "root_pkg" / "src").mkdir(parents=True)
  (tmp_path / "crates" / "root_pkg" / "src" / "lib.rs").write_text(
    "pub fn root_val() -> i32 { 1 }\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "sub" / "crates" / "sub_pkg" / "src").mkdir(parents=True)
  (tmp_path / "tools" / "sub" / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/sub_pkg"]\n',
    encoding="utf-8",
  )
  (tmp_path / "tools" / "sub" / "crates" / "sub_pkg" / "src" / "lib.rs").write_text(
    "pub fn sub_val() -> i32 { 1 }\n",
    encoding="utf-8",
  )
  run_git("add", ".")
  run_git(
    "-c",
    "user.name=Test",
    "-c",
    "user.email=test@example.com",
    "commit",
    "--no-gpg-sign",
    "-m",
    "init",
  )

  (tmp_path / "crates" / "root_pkg" / "src" / "lib.rs").write_text(
    "pub fn root_val() -> i32 { 2 }\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "sub" / "crates" / "sub_pkg" / "src" / "lib.rs").write_text(
    "pub fn sub_val() -> i32 { 2 }\n",
    encoding="utf-8",
  )

  nested_diff = mutants.collect_rust_diff(tmp_path, "main", manifest_path="tools/sub/Cargo.toml")
  assert "diff --git a/crates/sub_pkg/src/lib.rs b/crates/sub_pkg/src/lib.rs" in nested_diff
  assert "tools/sub/" not in nested_diff
  assert "root_pkg" not in nested_diff

  root_diff = mutants.collect_rust_diff(tmp_path, "main", manifest_path="Cargo.toml")
  assert "diff --git a/crates/root_pkg/src/lib.rs b/crates/root_pkg/src/lib.rs" in root_diff
  assert "sub_pkg" not in root_diff


def test_cli_multi_workspace_short_circuiting_and_explicit_manifest_isolation(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  (tmp_path / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/root"]\nexclude = ["tools/verifier"]\n',
    encoding="utf-8",
  )
  (tmp_path / "crates" / "root").mkdir(parents=True)
  (tmp_path / "crates" / "root" / "Cargo.toml").write_text(
    '[package]\nname = "root"\nversion = "0.1.0"\n',
    encoding="utf-8",
  )
  nested_dir = tmp_path / "tools" / "verifier"
  (nested_dir / "crates" / "checker").mkdir(parents=True)
  (nested_dir / "Cargo.toml").write_text(
    '[workspace]\nmembers = ["crates/checker"]\n',
    encoding="utf-8",
  )
  (nested_dir / "crates" / "checker" / "Cargo.toml").write_text(
    '[package]\nname = "checker"\nversion = "0.1.0"\n',
    encoding="utf-8",
  )
  (tmp_path / "project.toml").write_text(
    '[[targets]]\nid = "root"\ncargo_manifest = "crates/root/Cargo.toml"\n'
    '[[targets]]\nid = "checker"\ncargo_manifest = "tools/verifier/crates/checker/Cargo.toml"\n',
    encoding="utf-8",
  )
  (tmp_path / ".github").mkdir(parents=True)
  (tmp_path / ".github" / "ci.toml").write_text(
    '[[jobs]]\nid = "m1"\ntier = "mutants"\ntargets = ["root"]\n'
    '[[jobs]]\nid = "m2"\ntier = "mutants"\ntargets = ["checker"]\n',
    encoding="utf-8",
  )

  diffs_by_manifest: dict[str, str] = {
    "Cargo.toml": "",
    "tools/verifier/Cargo.toml": "",
  }
  status_by_manifest: dict[str, int] = {
    "Cargo.toml": 0,
    "tools/verifier/Cargo.toml": 0,
  }
  audited: list[str] = []

  def fake_collect(_repo: Path, _base: str, *, manifest_path: str = "Cargo.toml") -> str:
    return diffs_by_manifest[manifest_path]

  def fake_run(
    _repo: Path,
    _diff: str,
    *,
    manifest_path: str = "Cargo.toml",
    jobs: int | None = None,
    in_place: bool = False,
  ) -> int:
    _ = (jobs, in_place)
    audited.append(manifest_path)
    return status_by_manifest[manifest_path]

  monkeypatch.setattr(mutants, "collect_rust_diff", fake_collect)
  monkeypatch.setattr(mutants, "run_cargo_mutants", fake_run)

  # Both workspaces empty -> skip both cleanly.
  both_empty_out = io.StringIO()
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, out_stream=both_empty_out) == 0
  )
  assert audited == []
  assert "Cargo.toml" in both_empty_out.getvalue()
  assert "tools/verifier/Cargo.toml" in both_empty_out.getvalue()

  # Root empty, nested non-empty -> audit only nested workspace.
  diffs_by_manifest["tools/verifier/Cargo.toml"] = "diff --git a/crates/checker/src/lib.rs\n"
  nested_only_out = io.StringIO()
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, out_stream=nested_only_out) == 0
  )
  assert audited == ["tools/verifier/Cargo.toml"]
  assert "check-mutants (Cargo.toml): no workspace Rust diff" in nested_only_out.getvalue()

  # Both non-empty, second fails -> audits both, logs exit code, and returns 1.
  audited.clear()
  diffs_by_manifest["Cargo.toml"] = "diff --git a/crates/root/src/lib.rs\n"
  status_by_manifest["tools/verifier/Cargo.toml"] = 2
  fail_error = io.StringIO()
  assert (
    mutants.run_cli(
      ["--base", "origin/main"],
      repo_root=tmp_path,
      out_stream=io.StringIO(),
      error_stream=fail_error,
    )
    == 1
  )
  assert audited == ["Cargo.toml", "tools/verifier/Cargo.toml"]
  assert "exited with code 2" in fail_error.getvalue()

  # Both non-empty, first fails -> returns 1 immediately.
  audited.clear()
  status_by_manifest["Cargo.toml"] = 1
  status_by_manifest["tools/verifier/Cargo.toml"] = 0
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, out_stream=io.StringIO()) == 1
  )
  assert audited == ["Cargo.toml"]

  # Explicit --manifest-path audits only the requested workspace even when root has a diff.
  audited.clear()
  assert (
    mutants.run_cli(
      ["--base", "origin/main", "--manifest-path", "tools/verifier/Cargo.toml"],
      repo_root=tmp_path,
      out_stream=io.StringIO(),
    )
    == 0
  )
  assert audited == ["tools/verifier/Cargo.toml"]


def test_run_cargo_mutants_enforces_pinned_version_parity_with_ci_toml(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  ci_dir = tmp_path / ".github"
  ci_dir.mkdir(parents=True)
  (ci_dir / "ci.toml").write_text(
    '[toolchains.cargo-mutants]\nwith = { tool = "cargo-mutants@27.1.0" }\n',
    encoding="utf-8",
  )
  assert mutants.read_pinned_mutants_version(tmp_path) == "27.1.0"

  reported_version = "cargo-mutants 27.1.0\n"
  invoked_commands: list[list[str]] = []

  def fake_resolve(name: str, **_kwargs: object) -> str:
    return f"/opt/bin/{name}"

  def fake_run(command: list[str], **_kwargs: object) -> subprocess.CompletedProcess[str]:
    invoked_commands.append(command)
    if "--version" in command:
      return subprocess.CompletedProcess(command, 0, stdout=reported_version, stderr="")
    return subprocess.CompletedProcess(command, 0)

  monkeypatch.setattr(git_cli, "resolve_executable", fake_resolve)
  monkeypatch.setattr(mutants.subprocess, "run", fake_run)

  diff_text = "diff --git a/crates/core/src/lib.rs b/crates/core/src/lib.rs\n"
  assert mutants.run_cargo_mutants(tmp_path, diff_text, jobs=2) == 0
  assert invoked_commands[0] == ["/opt/bin/cargo", "mutants", "--version"]
  assert "--in-diff" in invoked_commands[1]

  reported_version = "cargo-mutants 26.0.0\n"
  with pytest.raises(
    RuntimeError,
    match=r"local '26\.0\.0' != pinned '27\.1\.0'.*--version 27\.1\.0",
  ):
    mutants.run_cargo_mutants(tmp_path, diff_text, jobs=2)


@pytest.mark.live_repo
def test_live_ci_toml_pins_cargo_mutants_version_and_discovers_workspaces() -> None:
  pinned = mutants.read_pinned_mutants_version(config.REPO_ROOT)
  assert pinned is not None
  parts = pinned.split(".")
  assert len(parts) == 3 and all(p.isascii() and p.isdigit() for p in parts)
  discovered = mutants.discover_workspace_manifests(config.REPO_ROOT)
  assert discovered == ("Cargo.toml", "tools/tarski/Cargo.toml")

  live_config = config.load_config()
  ci_manifests = sorted(
    mutants.resolve_manifest_path(
      config.REPO_ROOT,
      command.split("--manifest-path", 1)[1].strip().split()[0],
    )
    for job in live_config.jobs
    if job.tier == "mutants"
    for command in job.run
    if "--manifest-path" in command
  )
  assert sorted(discovered) == ci_manifests
