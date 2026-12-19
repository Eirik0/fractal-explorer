"""Pure declarative release-scope, subproject manifest, and Target-DAG matching helpers."""

import dataclasses
from collections.abc import Mapping
from pathlib import Path, PurePosixPath
from typing import cast

from tools.ci.config import (
  REPO_ROOT,
  TargetNode,
  load_project_targets,
  validate_pattern_exists,
)
from tools.ci.decoders import load_json_object, load_toml_object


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
  doc = load_toml_object(raw_text)
  raw_release = doc.get("release")
  if not isinstance(raw_release, Mapping):
    return ProjectReleaseConfig(ReleaseScope((), ()), (), None, targets)
  rel = cast("Mapping[str, object]", raw_release)

  primary_scope = ReleaseScope(
    trigger_targets=_parse_str_tuple(rel.get("trigger_targets"), "release.trigger_targets"),
    trigger_paths=_parse_str_tuple(rel.get("trigger_paths"), "release.trigger_paths"),
  )
  _validate_scope(primary_scope, targets, repo_root, "release")
  seen_prefixes: set[str] = {"v"}
  pages = _parse_pages_spec(rel.get("pages"), targets, repo_root, seen_prefixes)
  subprojects = _parse_subprojects_list(rel.get("subprojects"), targets, repo_root, seen_prefixes)
  return ProjectReleaseConfig(primary_scope, subprojects, pages, targets)


def read_manifest_base_version(
  repo_root: Path = REPO_ROOT,
  manifest_rel: str = "Cargo.toml",
) -> tuple[int, int]:
  """Read and validate the MAJOR.MINOR.0 version floor from a Cargo.toml or package.json."""
  manifest_path = repo_root / manifest_rel
  raw = manifest_path.read_text(encoding="utf-8")
  if manifest_path.suffix == ".json":
    json_data = load_json_object(raw)
    raw_json_ver = json_data.get("version")
    if not isinstance(raw_json_ver, str) or not raw_json_ver.strip():
      msg = f"Manifest '{manifest_rel}' does not declare a non-empty string 'version'"
      raise ValueError(msg)
    raw_version = raw_json_ver.strip()
  else:
    toml_data = load_toml_object(raw)
    raw_version = _extract_cargo_manifest_version(toml_data, manifest_rel)

  parsed = parse_exact_semver(raw_version)
  if parsed is None:
    msg = f"Invalid manifest version '{raw_version}' in '{manifest_rel}'; expected MAJOR.MINOR.0"
    raise ValueError(msg)
  major, minor, patch = parsed
  if patch != 0:
    msg = (
      f"Manifest version '{raw_version}' in '{manifest_rel}' must keep PATCH == 0 "
      "(CI stamps PATCH automatically)"
    )
    raise ValueError(msg)
  return major, minor


def read_release_names(
  repo_root: Path,
  *,
  fallback_stem: str = "app",
) -> tuple[str, str]:
  """Read (binary_name, archive_prefix) from project.toml [release], falling back safely."""
  manifest_path = repo_root / "project.toml"
  if manifest_path.is_file():
    doc = load_toml_object(manifest_path.read_text(encoding="utf-8"))
    raw_release = doc.get("release")
    if isinstance(raw_release, Mapping):
      rel = cast("Mapping[str, object]", raw_release)
      bin_name = str(rel.get("binary_name", "")).strip() or fallback_stem
      arc_prefix = str(rel.get("archive_prefix", "")).strip() or bin_name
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
    PurePosixPath(path).full_match(pat) for path in changed_files for pat in scope.trigger_paths
  ):
    return True
  for tid in _expand_target_closure(scope.trigger_targets, targets):
    node = targets[tid]
    for path in changed_files:
      posix = PurePosixPath(path)
      if any(posix.full_match(pat) for pat in node.paths) and not any(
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
    msg = "release.pages in project.toml must be a table"
    raise TypeError(msg)
  manifest_rel, tag_prefix, scope = _parse_scoped_tag_spec(
    cast("Mapping[str, object]", raw_pages), targets, repo_root, "release.pages"
  )
  if tag_prefix in seen_prefixes:
    msg = f"Duplicate or reserved pages tag_prefix '{tag_prefix}'"
    raise ValueError(msg)
  seen_prefixes.add(tag_prefix)
  return PagesReleaseSpec(manifest_path=manifest_rel, tag_prefix=tag_prefix, scope=scope)


def _parse_subprojects_list(
  raw_subs: object,
  targets: Mapping[str, TargetNode],
  repo_root: Path,
  seen_prefixes: set[str],
) -> tuple[SubprojectSpec, ...]:
  if raw_subs is None:
    return ()
  if not isinstance(raw_subs, list):
    msg = "release.subprojects in project.toml must be an array of tables"
    raise TypeError(msg)
  subprojects: list[SubprojectSpec] = []
  seen_ids: set[str] = set()
  for raw_sub in cast("list[object]", raw_subs):
    if not isinstance(raw_sub, Mapping):
      msg = "Each [[release.subprojects]] entry in project.toml must be a table"
      raise TypeError(msg)
    spec = _parse_subproject_spec(cast("Mapping[str, object]", raw_sub), targets, repo_root)
    if spec.id in seen_ids:
      msg = f"Duplicate [[release.subprojects]] id '{spec.id}'"
      raise ValueError(msg)
    if spec.tag_prefix in seen_prefixes:
      msg = f"Duplicate or reserved subproject tag_prefix '{spec.tag_prefix}'"
      raise ValueError(msg)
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
    msg = "Invalid [[release.subprojects]] entry: requires non-empty id"
    raise ValueError(msg)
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
    msg = f"Invalid {owner} entry: requires non-empty manifest_path and safe ASCII tag_prefix"
    raise ValueError(msg)
  scope = ReleaseScope(
    trigger_targets=_parse_str_tuple(entry.get("trigger_targets"), f"{owner}.trigger_targets"),
    trigger_paths=_parse_str_tuple(entry.get("trigger_paths"), f"{owner}.trigger_paths"),
  )
  if not scope.is_scoped():
    msg = f"{owner} must declare at least one trigger_targets or trigger_paths entry"
    raise ValueError(msg)
  _validate_scope(scope, targets, repo_root, owner)
  return manifest_path, tag_prefix, scope


def _validate_scope(
  scope: ReleaseScope,
  targets: Mapping[str, TargetNode],
  repo_root: Path,
  owner: str,
) -> None:
  for tid in scope.trigger_targets:
    if tid not in targets:
      msg = f"{owner}.trigger_targets references unknown target '{tid}'"
      raise ValueError(msg)
  for pat in scope.trigger_paths:
    validate_pattern_exists(pat, repo_root)


def _parse_str_tuple(raw: object, field_name: str) -> tuple[str, ...]:
  if raw is None:
    return ()
  if not isinstance(raw, list):
    msg = f"{field_name} must be a list of strings"
    raise TypeError(msg)
  items: list[str] = []
  for item in cast("list[object]", raw):
    if not isinstance(item, str) or not item.strip():
      msg = f"{field_name} entries must be non-empty strings"
      raise ValueError(msg)
    items.append(item.strip())
  return tuple(items)


def _is_safe_tag_prefix(prefix: str) -> bool:
  return (
    bool(prefix)
    and not prefix.startswith("-")
    and ".." not in prefix
    and all(ch in SAFE_TAG_CHARS for ch in prefix)
  )


def _expand_target_closure(
  start_ids: tuple[str, ...],
  targets: Mapping[str, TargetNode],
) -> set[str]:
  visited: set[str] = set()
  stack = list(start_ids)
  while stack:
    cur = stack.pop()
    if cur in visited or cur not in targets:
      continue
    visited.add(cur)
    node = targets[cur]
    stack.extend(node.deps)
    stack.extend(node.artifact_deps)
  return visited


def _extract_cargo_manifest_version(toml_data: Mapping[str, object], manifest_rel: str) -> str:
  raw_workspace = toml_data.get("workspace")
  if isinstance(raw_workspace, Mapping):
    raw_ws_pkg = cast("Mapping[str, object]", raw_workspace).get("package")
    if isinstance(raw_ws_pkg, Mapping) and "version" in raw_ws_pkg:
      return str(cast("Mapping[str, object]", raw_ws_pkg)["version"])
  raw_pkg = toml_data.get("package")
  if isinstance(raw_pkg, Mapping) and "version" in raw_pkg:
    return str(cast("Mapping[str, object]", raw_pkg)["version"])
  msg = (
    f"Manifest '{manifest_rel}' does not declare a version under [workspace.package] or [package]"
  )
  raise ValueError(msg)
