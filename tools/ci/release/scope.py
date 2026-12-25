"""Pure declarative release-scope, subproject manifest, and Target-DAG matching helpers."""

import dataclasses
from collections.abc import Mapping
from pathlib import Path, PurePosixPath
from typing import cast

from tools.ci.config import REPO_ROOT
from tools.ci.decoders import load_json_object, load_toml_object
from tools.ci.targets import TargetNode, load_project_targets, validate_pattern_exists


EXPECTED_SEMVER_PARTS = 3
SAFE_TAG_CHARS = frozenset("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._/-")


@dataclasses.dataclass(frozen=True)
class ReleaseScope:
  """Declarative target and path-glob scope controlling when a version tag is bumped."""

  trigger_targets: tuple[str, ...]
  trigger_paths: tuple[str, ...]

  def is_scoped(self) -> bool:
    """Return True when at least one target or path filter restricts version bumping."""
    return bool(self.trigger_targets or self.trigger_paths)


@dataclasses.dataclass(frozen=True)
class SubprojectSpec:
  """Declarative configuration for one independently versioned non-release subproject."""

  id: str
  manifest_path: str
  tag_prefix: str
  scope: ReleaseScope


@dataclasses.dataclass(frozen=True)
class PagesReleaseSpec:
  """Declarative configuration for tag-anchored static site / Pages deployments."""

  manifest_path: str
  tag_prefix: str
  scope: ReleaseScope


@dataclasses.dataclass(frozen=True)
class ProjectReleaseConfig:
  """Unified declarative release configuration loaded once from project.toml."""

  primary_scope: ReleaseScope
  subprojects: tuple[SubprojectSpec, ...]
  pages: PagesReleaseSpec | None
  targets: dict[str, TargetNode]


def load_project_release_bundle(repo_root: Path) -> ProjectReleaseConfig:
  """Load primary [release], optional [release.pages], [[release.subprojects]], and Target-DAG."""
  manifest_path = repo_root / "project.toml"
  if not manifest_path.is_file():
    return ProjectReleaseConfig(ReleaseScope((), ()), (), None, {})

  raw_text = manifest_path.read_text(encoding="utf-8")
  targets = load_project_targets(repo_root, raw_text)
  document = load_toml_object(raw_text)
  raw_release = document.get("release")
  if not isinstance(raw_release, Mapping):
    return ProjectReleaseConfig(ReleaseScope((), ()), (), None, targets)
  release_table = cast("Mapping[str, object]", raw_release)

  primary_scope = ReleaseScope(
    trigger_targets=_parse_str_tuple(
      release_table.get("trigger_targets"), "release.trigger_targets"
    ),
    trigger_paths=_parse_str_tuple(release_table.get("trigger_paths"), "release.trigger_paths"),
  )
  _validate_scope(primary_scope, targets, repo_root, "release")
  seen_prefixes: set[str] = {"v"}
  pages = _parse_pages_spec(release_table.get("pages"), targets, repo_root, seen_prefixes)
  subprojects = _parse_subprojects_list(
    release_table.get("subprojects"), targets, repo_root, seen_prefixes
  )
  return ProjectReleaseConfig(primary_scope, subprojects, pages, targets)


def read_manifest_base_version(
  repo_root: Path = REPO_ROOT,
  manifest_path: str = "Cargo.toml",
) -> tuple[int, int]:
  """Read and validate the MAJOR.MINOR.0 version floor from a Cargo.toml or package.json."""
  resolved_manifest = repo_root / manifest_path
  raw = resolved_manifest.read_text(encoding="utf-8")
  if resolved_manifest.suffix == ".json":
    json_data = load_json_object(raw)
    raw_json_version = json_data.get("version")
    if not isinstance(raw_json_version, str) or not raw_json_version.strip():
      message = f"Manifest '{manifest_path}' does not declare a non-empty string 'version'"
      raise ValueError(message)
    raw_version = raw_json_version.strip()
  else:
    toml_data = load_toml_object(raw)
    raw_version = _extract_cargo_manifest_version(toml_data, manifest_path)

  parsed = parse_exact_semver(raw_version)
  if parsed is None:
    message = (
      f"Invalid manifest version '{raw_version}' in '{manifest_path}'; expected MAJOR.MINOR.0"
    )
    raise ValueError(message)
  major, minor, patch = parsed
  if patch != 0:
    message = (
      f"Manifest version '{raw_version}' in '{manifest_path}' must keep PATCH == 0 "
      "(CI stamps PATCH automatically)"
    )
    raise ValueError(message)
  return major, minor


def read_release_names(
  repo_root: Path,
  *,
  fallback_stem: str = "app",
) -> tuple[str, str]:
  """Read (binary_name, archive_prefix) from project.toml [release], falling back safely."""
  manifest_path = repo_root / "project.toml"
  if manifest_path.is_file():
    document = load_toml_object(manifest_path.read_text(encoding="utf-8"))
    raw_release = document.get("release")
    if isinstance(raw_release, Mapping):
      release_table = cast("Mapping[str, object]", raw_release)
      bin_name = str(release_table.get("binary_name", "")).strip() or fallback_stem
      arc_prefix = str(release_table.get("archive_prefix", "")).strip() or bin_name
      return bin_name, arc_prefix
  return fallback_stem, fallback_stem


def matches_release_scope(
  changed_files: tuple[str, ...],
  scope: ReleaseScope,
  targets: Mapping[str, TargetNode],
) -> bool:
  """Return True when any path in changed_files hits scope.trigger_paths or expanded targets."""
  if not changed_files:
    return False
  if any(
    PurePosixPath(path).full_match(pattern)
    for path in changed_files
    for pattern in scope.trigger_paths
  ):
    return True
  for target_id in _expand_target_closure(scope.trigger_targets, targets):
    node = targets[target_id]
    for path in changed_files:
      posix = PurePosixPath(path)
      if any(posix.full_match(pattern) for pattern in node.paths) and not any(
        posix.full_match(exc) for exc in node.exclude_paths
      ):
        return True
  return False


def parse_exact_semver(raw: str) -> tuple[int, int, int] | None:
  """Parse a strict ASCII MAJOR.MINOR.PATCH string or return None."""
  parts = raw.split(".")
  if len(parts) != EXPECTED_SEMVER_PARTS or not all(
    part.isascii() and part.isdigit() for part in parts
  ):
    return None
  return int(parts[0]), int(parts[1]), int(parts[2])


def _parse_pages_spec(
  raw_pages: object,
  targets: Mapping[str, TargetNode],
  repo_root: Path,
  seen_prefixes: set[str],
) -> PagesReleaseSpec | None:
  if raw_pages is None:
    return None
  if not isinstance(raw_pages, Mapping):
    message = "release.pages in project.toml must be a table"
    raise TypeError(message)
  manifest_path, tag_prefix, scope = _parse_scoped_tag_spec(
    cast("Mapping[str, object]", raw_pages), targets, repo_root, "release.pages"
  )
  if tag_prefix in seen_prefixes:
    message = f"Duplicate or reserved pages tag_prefix '{tag_prefix}'"
    raise ValueError(message)
  seen_prefixes.add(tag_prefix)
  return PagesReleaseSpec(manifest_path=manifest_path, tag_prefix=tag_prefix, scope=scope)


def _parse_subprojects_list(
  raw_subprojects: object,
  targets: Mapping[str, TargetNode],
  repo_root: Path,
  seen_prefixes: set[str],
) -> tuple[SubprojectSpec, ...]:
  if raw_subprojects is None:
    return ()
  if not isinstance(raw_subprojects, list):
    message = "release.subprojects in project.toml must be an array of tables"
    raise TypeError(message)
  subprojects: list[SubprojectSpec] = []
  seen_ids: set[str] = set()
  for raw_subproject in cast("list[object]", raw_subprojects):
    if not isinstance(raw_subproject, Mapping):
      message = "Each [[release.subprojects]] entry in project.toml must be a table"
      raise TypeError(message)
    spec = _parse_subproject_spec(cast("Mapping[str, object]", raw_subproject), targets, repo_root)
    if spec.id in seen_ids:
      message = f"Duplicate [[release.subprojects]] id '{spec.id}'"
      raise ValueError(message)
    if spec.tag_prefix in seen_prefixes:
      message = f"Duplicate or reserved subproject tag_prefix '{spec.tag_prefix}'"
      raise ValueError(message)
    seen_ids.add(spec.id)
    seen_prefixes.add(spec.tag_prefix)
    subprojects.append(spec)
  return tuple(subprojects)


def _parse_subproject_spec(
  entry: Mapping[str, object],
  targets: Mapping[str, TargetNode],
  repo_root: Path,
) -> SubprojectSpec:
  sub_id = str(entry.get("id", "")).strip()
  if not sub_id:
    message = "Invalid [[release.subprojects]] entry: requires non-empty id"
    raise ValueError(message)
  manifest_path, tag_prefix, scope = _parse_scoped_tag_spec(
    entry, targets, repo_root, f"release.subprojects[{sub_id}]"
  )
  return SubprojectSpec(
    id=sub_id,
    manifest_path=manifest_path,
    tag_prefix=tag_prefix,
    scope=scope,
  )


def _parse_scoped_tag_spec(
  entry: Mapping[str, object],
  targets: Mapping[str, TargetNode],
  repo_root: Path,
  owner: str,
) -> tuple[str, str, ReleaseScope]:
  manifest_path = str(entry.get("manifest_path", "")).strip()
  tag_prefix = str(entry.get("tag_prefix", "")).strip()
  if not manifest_path or not _is_safe_tag_prefix(tag_prefix):
    message = f"Invalid {owner} entry: requires non-empty manifest_path and safe ASCII tag_prefix"
    raise ValueError(message)
  scope = ReleaseScope(
    trigger_targets=_parse_str_tuple(entry.get("trigger_targets"), f"{owner}.trigger_targets"),
    trigger_paths=_parse_str_tuple(entry.get("trigger_paths"), f"{owner}.trigger_paths"),
  )
  if not scope.is_scoped():
    message = f"{owner} must declare at least one trigger_targets or trigger_paths entry"
    raise ValueError(message)
  _validate_scope(scope, targets, repo_root, owner)
  return manifest_path, tag_prefix, scope


def _validate_scope(
  scope: ReleaseScope,
  targets: Mapping[str, TargetNode],
  repo_root: Path,
  owner: str,
) -> None:
  for target_id in scope.trigger_targets:
    if target_id not in targets:
      message = f"{owner}.trigger_targets references unknown target '{target_id}'"
      raise ValueError(message)
  for pattern in scope.trigger_paths:
    validate_pattern_exists(pattern, repo_root)


def _parse_str_tuple(raw: object, field_name: str) -> tuple[str, ...]:
  if raw is None:
    return ()
  if not isinstance(raw, list):
    message = f"{field_name} must be a list of strings"
    raise TypeError(message)
  items: list[str] = []
  for item in cast("list[object]", raw):
    if not isinstance(item, str) or not item.strip():
      message = f"{field_name} entries must be non-empty strings"
      raise ValueError(message)
    items.append(item.strip())
  return tuple(items)


def _is_safe_tag_prefix(prefix: str) -> bool:
  return (
    bool(prefix)
    and not prefix.startswith("-")
    and ".." not in prefix
    and all(char in SAFE_TAG_CHARS for char in prefix)
  )


def _expand_target_closure(
  start_ids: tuple[str, ...],
  targets: Mapping[str, TargetNode],
) -> set[str]:
  visited: set[str] = set()
  stack = list(start_ids)
  while stack:
    current = stack.pop()
    if current in visited or current not in targets:
      continue
    visited.add(current)
    node = targets[current]
    stack.extend(node.deps)
    stack.extend(node.artifact_deps)
  return visited


def _extract_cargo_manifest_version(toml_data: Mapping[str, object], manifest_path: str) -> str:
  raw_workspace = toml_data.get("workspace")
  if isinstance(raw_workspace, Mapping):
    raw_workspace_package = cast("Mapping[str, object]", raw_workspace).get("package")
    if isinstance(raw_workspace_package, Mapping) and "version" in raw_workspace_package:
      return str(cast("Mapping[str, object]", raw_workspace_package)["version"])
  raw_package = toml_data.get("package")
  if isinstance(raw_package, Mapping) and "version" in raw_package:
    return str(cast("Mapping[str, object]", raw_package)["version"])
  message = (
    f"Manifest '{manifest_path}' does not declare a version under [workspace.package] or [package]"
  )
  raise ValueError(message)
