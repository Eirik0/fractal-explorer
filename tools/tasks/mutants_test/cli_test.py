"""CLI option, shard/job resolution, and multi-workspace dispatch tests for tools.tasks.mutants."""

import io
from pathlib import Path

import pytest

from tools.ci import git_cli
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


def test_resolve_shard_defaults_env_precedence_and_bounds() -> None:
  assert mutants.resolve_shard(env={}) is None
  assert mutants.resolve_shard(env={"CARGO_MUTANTS_SHARD": ""}) is None
  assert mutants.resolve_shard(env={"CARGO_MUTANTS_SHARD": " 2/4 "}) == "2/4"
  assert mutants.resolve_shard("0/4", env={"CARGO_MUTANTS_SHARD": "2/4"}) == "0/4"
  assert mutants.resolve_shard("0/1", env={}) == "0/1"

  for bad in ("", "4/4", "5/4", "0/0", "-1/4", "abc", "1/2/3", "1/"):
    with pytest.raises(ValueError, match="Invalid --shard value"):
      mutants.resolve_shard(bad, env={})
  with pytest.raises(ValueError, match="Invalid CARGO_MUTANTS_SHARD value"):
    mutants.resolve_shard(env={"CARGO_MUTANTS_SHARD": "4/4"})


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

  bad_shard_error = io.StringIO()
  assert mutants.run_cli(["--shard", "4/4"], repo_root=tmp_path, error_stream=bad_shard_error) == 1
  assert "Invalid --shard value" in bad_shard_error.getvalue()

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
  audited: list[tuple[str, str | None]] = []

  def fake_collect(_repo: Path, _base: str, *, manifest_path: str = "Cargo.toml") -> str:
    return diffs_by_manifest[manifest_path]

  def fake_run(
    _repo: Path,
    _diff: str,
    options: mutants.RunOptions | None = None,
  ) -> int:
    resolved = mutants.RunOptions() if options is None else options
    audited.append((resolved.manifest_path, resolved.shard))
    return status_by_manifest[resolved.manifest_path]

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
  assert audited == [("tools/verifier/Cargo.toml", None)]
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
  assert audited == [("Cargo.toml", None), ("tools/verifier/Cargo.toml", None)]
  assert "exited with code 2" in fail_error.getvalue()

  # Both non-empty, first fails -> returns 1 immediately.
  audited.clear()
  status_by_manifest["Cargo.toml"] = 1
  status_by_manifest["tools/verifier/Cargo.toml"] = 0
  assert (
    mutants.run_cli(["--base", "origin/main"], repo_root=tmp_path, out_stream=io.StringIO()) == 1
  )
  assert audited == [("Cargo.toml", None)]

  # Explicit --manifest-path and --shard audit only the requested workspace and shard.
  audited.clear()
  assert (
    mutants.run_cli(
      ["--base", "origin/main", "--manifest-path", "tools/verifier/Cargo.toml", "--shard", "2/4"],
      repo_root=tmp_path,
      out_stream=io.StringIO(),
    )
    == 0
  )
  assert audited == [("tools/verifier/Cargo.toml", "2/4")]
