"""Unit tests for tools.ci.release.scope."""

from pathlib import Path

import pytest

from tools.ci import targets as ci_targets
from tools.ci.release import scope as release_scope


def test_matches_release_scope_expands_deps_and_artifact_deps_respecting_excludes() -> None:
  targets = {
    "core": ci_targets.TargetNode(
      id="core",
      stratum="s1",
      paths=("crates/core/**",),
      exclude_paths=(),
      deps=(),
      artifact_deps=(),
    ),
    "ui": ci_targets.TargetNode(
      id="ui",
      stratum="s1",
      paths=("web-ui/**",),
      exclude_paths=("web-ui/smoke_test.ts",),
      deps=(),
      artifact_deps=(),
    ),
    "server": ci_targets.TargetNode(
      id="server",
      stratum="s1",
      paths=("crates/server/**",),
      exclude_paths=(),
      deps=("core",),
      artifact_deps=("ui",),
    ),
  }
  scope = release_scope.ReleaseScope(
    trigger_targets=("server",),
    trigger_paths=("Cargo.toml",),
  )

  assert release_scope.matches_release_scope(("docs/guide.md",), scope, targets) is False
  assert release_scope.matches_release_scope(("web-ui/smoke_test.ts",), scope, targets) is False
  assert release_scope.matches_release_scope(("crates/core/src/lib.rs",), scope, targets) is True
  assert release_scope.matches_release_scope(("web-ui/src/main.ts",), scope, targets) is True
  assert release_scope.matches_release_scope(("Cargo.toml",), scope, targets) is True


def test_read_manifest_base_version_supports_cargo_and_json_and_validates_errors(
  tmp_path: Path,
) -> None:
  (tmp_path / "Cargo.toml").write_text('[package]\nversion = "1.4.0"\n', encoding="utf-8")
  assert release_scope.read_manifest_base_version(tmp_path) == (1, 4)

  (tmp_path / "ext.json").write_text('{"version": "0.3.0"}\n', encoding="utf-8")
  assert release_scope.read_manifest_base_version(tmp_path, "ext.json") == (0, 3)

  (tmp_path / "missing.json").write_text('{"name": "no-version"}\n', encoding="utf-8")
  with pytest.raises(ValueError, match="non-empty string 'version'"):
    release_scope.read_manifest_base_version(tmp_path, "missing.json")

  (tmp_path / "bad.json").write_text('{"version": "0.3.2"}\n', encoding="utf-8")
  with pytest.raises(ValueError, match="PATCH == 0"):
    release_scope.read_manifest_base_version(tmp_path, "bad.json")


def test_load_project_release_bundle_rejects_missing_trigger_paths(tmp_path: Path) -> None:
  (tmp_path / "project.toml").write_text(
    '[release]\ntrigger_paths = ["tools/nonexistent/**"]\n',
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match="does not exist"):
    release_scope.load_project_release_bundle(tmp_path)
