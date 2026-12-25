"""Typed loader and static validator for the `project.toml` `[[targets]]` Target-DAG."""

import dataclasses
import graphlib
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from tools.ci.decoders import load_toml_object


DEFAULT_PROJECT_MANIFEST_PATH = "project.toml"
VALID_STRATA = frozenset({"s0", "s1", "s2"})
WILDCARD_CHARS = frozenset({"*", "?"})
UNSUPPORTED_GLOB_CHARS = frozenset({"[", "]", "{", "}"})


@dataclasses.dataclass(frozen=True)
class TargetNode:
  """Declarative target node in the repository Target-DAG."""

  id: str
  stratum: str
  paths: tuple[str, ...]
  exclude_paths: tuple[str, ...] = ()
  deps: tuple[str, ...] = ()
  artifact_deps: tuple[str, ...] = ()


def load_project_targets(
  repo_root: Path,
  project_toml: str | None = None,
) -> dict[str, TargetNode]:
  """Load and validate the `[[targets]]` Target-DAG from `project.toml`."""
  raw_text = project_toml
  if raw_text is None:
    manifest_path = repo_root / DEFAULT_PROJECT_MANIFEST_PATH
    if not manifest_path.is_file():
      return {}
    raw_text = manifest_path.read_text(encoding="utf-8")

  document = load_toml_object(raw_text)
  raw_targets = document.get("targets", ())
  if not isinstance(raw_targets, Sequence) or isinstance(raw_targets, (str, bytes)):
    return {}

  nodes: dict[str, TargetNode] = {}
  for item in cast("Sequence[object]", raw_targets):
    if not isinstance(item, Mapping):
      continue
    node = _parse_target_node(cast("Mapping[str, object]", item), repo_root)
    if node.id in nodes:
      message = f"Duplicate target id '{node.id}' in {DEFAULT_PROJECT_MANIFEST_PATH}"
      raise ValueError(message)
    nodes[node.id] = node

  _validate_target_dag(nodes)
  return nodes


def validate_pattern_exists(pattern: str, repo_root: Path) -> None:
  """Validate glob syntax and verify that a literal file or glob directory prefix exists."""
  validate_glob_syntax(pattern)
  if not any(char in pattern for char in WILDCARD_CHARS):
    if not (repo_root / pattern).is_file():
      message = f"Configured CI file path '{pattern}' does not exist under {repo_root}"
      raise ValueError(message)
    return

  prefix_parts: list[str] = []
  for segment in pattern.split("/"):
    if any(char in segment for char in WILDCARD_CHARS):
      break
    prefix_parts.append(segment)
  if prefix_parts:
    prefix_path = "/".join(prefix_parts)
    if not (repo_root / prefix_path).is_dir():
      message = f"Configured CI directory prefix '{prefix_path}' (from '{pattern}') does not exist"
      raise ValueError(message)


def validate_glob_syntax(pattern: str) -> None:
  """Validate that a CI path pattern is canonical POSIX and uses only supported wildcards."""
  if _is_non_canonical_path(pattern):
    message = (
      f"Non-canonical CI path '{pattern}'; must be a repo-relative POSIX path without "
      "'./', '//', or trailing '/'"
    )
    raise ValueError(message)
  if any(char in pattern for char in UNSUPPORTED_GLOB_CHARS):
    message = (
      f"Unsupported glob syntax in CI path '{pattern}'; only '*', '**', and '?' are supported"
    )
    raise ValueError(message)


def _parse_target_node(entry: Mapping[str, object], repo_root: Path) -> TargetNode:
  target_id = str(entry["id"])
  stratum = str(entry["stratum"]).lower()
  if stratum not in VALID_STRATA:
    message = f"Target '{target_id}' has invalid stratum '{stratum}'"
    raise ValueError(message)
  raw_paths = [str(p) for p in cast("Sequence[object]", entry.get("paths", ()))]
  if not raw_paths:
    message = f"Target '{target_id}' must declare non-empty paths"
    raise ValueError(message)
  for pattern in raw_paths:
    validate_pattern_exists(pattern, repo_root)
  exclude_paths = tuple(str(p) for p in cast("Sequence[object]", entry.get("exclude_paths", ())))
  for exclude_pattern in exclude_paths:
    validate_pattern_exists(exclude_pattern, repo_root)
  deps = tuple(str(d) for d in cast("Sequence[object]", entry.get("deps", ())))
  artifact_deps = tuple(str(d) for d in cast("Sequence[object]", entry.get("artifact_deps", ())))
  return TargetNode(
    id=target_id,
    stratum=stratum,
    paths=tuple(raw_paths),
    exclude_paths=exclude_paths,
    deps=deps,
    artifact_deps=artifact_deps,
  )


def _validate_target_dag(nodes: dict[str, TargetNode]) -> None:
  graph: dict[str, set[str]] = {}
  for target_id, node in nodes.items():
    edges: set[str] = set()
    for edge_kind, dep_ids in (("deps", node.deps), ("artifact_deps", node.artifact_deps)):
      for dep in dep_ids:
        if dep not in nodes:
          message = f"Target '{target_id}' depends on unknown target '{dep}' via {edge_kind}"
          raise ValueError(message)
        dep_stratum = nodes[dep].stratum
        if (node.stratum == "s0" and dep_stratum != "s0") or (
          node.stratum == "s1" and dep_stratum != "s1"
        ):
          message = (
            f"Stratum '{node.stratum}' target '{target_id}' cannot depend on "
            f"stratum '{dep_stratum}' target '{dep}' via {edge_kind}"
          )
          raise ValueError(message)
        edges.add(dep)
    graph[target_id] = edges
  try:
    tuple(graphlib.TopologicalSorter(graph).static_order())
  except graphlib.CycleError as error:
    message = f"Cycle detected in project.toml Target-DAG: {error}"
    raise ValueError(message) from error


def _is_non_canonical_path(pattern: str) -> bool:
  return (
    not pattern
    or pattern.startswith(("./", "/"))
    or pattern.endswith("/")
    or "\\" in pattern
    or "//" in pattern
  )
