"""Typed loader and static validator for project.toml Target-DAG and .github/ci.toml."""

import dataclasses
import graphlib
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from tools.ci.decoders import load_toml_object


REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_CONFIG_PATH = REPO_ROOT / ".github" / "ci.toml"
DEFAULT_PROJECT_MANIFEST_PATH = "project.toml"
DEFAULT_JOB_TIMEOUT_MINUTES = 15

VALID_STRATA = frozenset({"s0", "s1", "s2"})
VALID_JOB_TIERS = frozenset({"check", "deep", "mutants"})
SUPPORTED_PREBUILT_TOOLS = frozenset({"tarski"})
WILDCARD_CHARS = frozenset({"*", "?"})
UNSUPPORTED_GLOB_CHARS = frozenset({"[", "]", "{", "}"})
ROOT_LINTER_CONFIG_OWNERS: dict[str, tuple[str, ...]] = {
  ".clippy.toml": ("check-lint-rust", "check-tarski"),
  ".cspell.json": ("check-spelling", "check-architecture"),
  ".editorconfig": ("check-format-oxfmt",),
  ".oxfmtrc.json": ("check-format-oxfmt",),
  ".oxlintrc.json": ("check-lint-ts",),
  ".ruff.toml": ("check-format-python", "check-lint-python"),
  ".rumdl.toml": ("check-lint-markdown",),
  ".rustfmt.toml": ("check-format-rust",),
  ".tombi.toml": ("check-format-toml", "check-lint-toml"),
  "deny.toml": ("check-deny",),
  "knip.json": ("check-lint-ts", "check-architecture"),
}


@dataclasses.dataclass(frozen=True)
class ToolchainSpec:
  """Reusable setup action step declared in [toolchains.*]."""

  name: str
  uses: str
  with_args: dict[str, str]
  comment: str | None = None


@dataclasses.dataclass(frozen=True)
class MatrixOs:
  """A runner operating-system entry for cross-platform unrolled jobs."""

  id: str
  name: str
  os: str


@dataclasses.dataclass(frozen=True)
class TargetNode:
  """Declarative target node in the repository Target-DAG."""

  id: str
  stratum: str
  paths: tuple[str, ...]
  exclude_paths: tuple[str, ...] = ()
  deps: tuple[str, ...] = ()
  artifact_deps: tuple[str, ...] = ()


@dataclasses.dataclass(frozen=True)
class JobSpec:
  """Declarative specification of a logical CI job in the workflow DAG."""

  id: str
  emoji: str
  toolchains: tuple[ToolchainSpec, ...]
  needs: tuple[str, ...]
  os_matrix: bool
  paths: tuple[str, ...]
  step_name: str
  run: tuple[str, ...]
  targets: tuple[str, ...] = ()
  filter_globs: tuple[str, ...] = ()
  include_artifact_deps: bool = False
  tool_deps: tuple[str, ...] = ()
  produces_tool: str | None = None
  timeout_minutes: int = DEFAULT_JOB_TIMEOUT_MINUTES
  fetch_depth: int | None = None
  tier: str = "check"
  pr_only: bool = False
  env: dict[str, str] = dataclasses.field(default_factory=dict)


@dataclasses.dataclass(frozen=True)
class ExpandedJobLeg:
  """Concrete per-OS GitHub Actions YAML job unrolled from a logical JobSpec."""

  yaml_id: str
  job: JobSpec
  runner: MatrixOs
  is_primary: bool


@dataclasses.dataclass(frozen=True)
class CiConfig:
  """Validated top-level CI configuration compiled from project.toml and .github/ci.toml."""

  name: str
  env: dict[str, str]
  always_trigger_paths: tuple[str, ...]
  matrix_os: tuple[MatrixOs, ...]
  targets: dict[str, TargetNode]
  jobs: tuple[JobSpec, ...]


def load_config(
  config_path: Path | None = None,
  repo_root: Path | None = None,
) -> CiConfig:
  """Load and statically validate .github/ci.toml and project.toml against repository paths."""
  resolved_config = DEFAULT_CONFIG_PATH if config_path is None else config_path
  resolved_root = REPO_ROOT if repo_root is None else repo_root
  return parse_config(
    resolved_config.read_text(encoding="utf-8"),
    config_name=resolved_config.name,
    repo_root=resolved_root,
  )


def parse_config(
  raw_toml: str,
  *,
  config_name: str = "ci.toml",
  repo_root: Path | None = None,
  project_toml: str | None = None,
) -> CiConfig:
  """Parse and statically validate CI TOML text against repository paths and Target-DAG rules."""
  resolved_root = REPO_ROOT if repo_root is None else repo_root
  raw = load_toml_object(raw_toml)
  targets = load_project_targets(resolved_root, project_toml)
  context = _build_parse_context(raw, targets, resolved_root)

  always_trigger = tuple(cast("list[str]", raw["always_trigger_paths"]))
  for pattern in always_trigger:
    validate_pattern_exists(pattern, resolved_root)

  raw_jobs = cast("list[dict[str, object]]", raw["jobs"])
  jobs = tuple(_parse_job(entry, context) for entry in raw_jobs)

  _check_unused_context_entries(context, config_name)
  _validate_job_and_tool_dag(jobs, targets)
  _validate_root_linter_config_triggers(jobs, always_trigger, resolved_root)

  matrix_os = _parse_matrix_os(cast("list[dict[str, str]]", raw["matrix_os"]))
  raw_env = cast("dict[str, str]", raw["env"])
  return CiConfig(
    name=str(raw["name"]),
    env=dict(raw_env),
    always_trigger_paths=always_trigger,
    matrix_os=matrix_os,
    targets=targets,
    jobs=jobs,
  )


def expand_job_legs(config: CiConfig) -> tuple[ExpandedJobLeg, ...]:
  """Expand logical CI jobs into concrete static per-OS GitHub Actions job legs."""
  primary_os = config.matrix_os[0]
  legs: list[ExpandedJobLeg] = []
  for job in config.jobs:
    runners = config.matrix_os if job.os_matrix else (primary_os,)
    for i, runner in enumerate(runners):
      is_primary = i == 0
      yaml_id = job.id if is_primary else f"{job.id}-{runner.id}"
      legs.append(ExpandedJobLeg(yaml_id=yaml_id, job=job, runner=runner, is_primary=is_primary))
  return tuple(legs)


def load_project_targets(
  repo_root: Path,
  project_toml: str | None = None,
) -> dict[str, TargetNode]:
  """Load and validate the [[targets]] Target-DAG from project.toml."""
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
  _validate_glob_syntax_only(pattern)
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


@dataclasses.dataclass(frozen=True)
class _ParseContext:
  toolchains: dict[str, ToolchainSpec]
  used_toolchains: set[str]
  path_groups: dict[str, tuple[str, ...]]
  used_groups: set[str]
  targets: dict[str, TargetNode]
  repo_root: Path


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


def _build_parse_context(
  raw: dict[str, object],
  targets: dict[str, TargetNode],
  repo_root: Path,
) -> _ParseContext:
  raw_toolchains = cast("dict[str, dict[str, object]]", raw["toolchains"])
  raw_groups = cast("dict[str, list[str]]", raw.get("path_groups", {}))
  return _ParseContext(
    toolchains=_parse_toolchain_definitions(raw_toolchains, repo_root),
    used_toolchains=set(),
    path_groups={name: tuple(entries) for name, entries in raw_groups.items()},
    used_groups=set(),
    targets=targets,
    repo_root=repo_root,
  )


def _parse_toolchain_definitions(
  raw_toolchains: dict[str, dict[str, object]],
  repo_root: Path,
) -> dict[str, ToolchainSpec]:
  definitions: dict[str, ToolchainSpec] = {}
  for key, entry in raw_toolchains.items():
    uses = str(entry["uses"])
    if uses.startswith("./"):
      message = (
        f"Toolchain '{key}' action '{uses}' must use GitHub's '$/' self-repository syntax "
        "instead of './'"
      )
      raise ValueError(message)
    if uses.startswith("$/"):
      action_file = repo_root / uses.removeprefix("$/") / "action.yaml"
      if not action_file.is_file():
        message = f"Toolchain '{key}' action '{uses}' does not exist at {action_file}"
        raise ValueError(message)
    raw_with = cast("dict[str, str]", entry.get("with", {}))
    raw_comment = entry.get("comment")
    comment = str(raw_comment) if raw_comment is not None else None
    definitions[key] = ToolchainSpec(
      name=str(entry["name"]), uses=uses, with_args=dict(raw_with), comment=comment
    )
  return definitions


def _parse_job(raw_job: dict[str, object], context: _ParseContext) -> JobSpec:
  job_id = str(raw_job["id"])
  raw_run = cast("list[str]", raw_job["run"])
  raw_paths = cast("list[str]", raw_job.get("paths", []))
  raw_targets = cast("list[str]", raw_job.get("targets", []))
  raw_filters = cast("list[str]", raw_job.get("filter_globs", []))
  tool_deps = tuple(cast("list[str]", raw_job.get("tool_deps", [])))
  if not raw_run or not (raw_paths or raw_targets):
    message = (
      f"Job '{job_id}' must declare non-empty 'run' and at least one 'targets' or 'paths' entry"
    )
    raise ValueError(message)

  raw_tier = raw_job.get("tier", "check")
  if not isinstance(raw_tier, str) or raw_tier not in VALID_JOB_TIERS:
    message = (
      f"Invalid tier '{raw_tier}' on job '{job_id}' (expected one of {sorted(VALID_JOB_TIERS)})"
    )
    raise ValueError(message)

  resolved_targets = _resolve_job_targets(job_id, raw_targets, context.targets)
  for pattern in raw_filters:
    _validate_glob_syntax_only(pattern)

  raw_timeout = raw_job.get("timeout_minutes", DEFAULT_JOB_TIMEOUT_MINUTES)
  if isinstance(raw_timeout, bool) or not isinstance(raw_timeout, int) or raw_timeout < 1:
    message = f"Job '{job_id}' timeout_minutes must be a positive integer (got {raw_timeout!r})"
    raise ValueError(message)

  raw_produces = raw_job.get("produces_tool")
  produces_tool = str(raw_produces) if raw_produces is not None else None
  toolchain_names = cast("list[str]", raw_job.get("toolchains", []))
  return JobSpec(
    id=job_id,
    emoji=str(raw_job["emoji"]),
    toolchains=_resolve_job_toolchains(job_id, toolchain_names, bool(tool_deps), context),
    needs=tuple(cast("list[str]", raw_job.get("needs", []))),
    os_matrix=bool(raw_job.get("os_matrix", False)),
    paths=_expand_job_paths(raw_paths, context) if raw_paths else (),
    step_name=str(raw_job["step_name"]),
    run=tuple(raw_run),
    targets=resolved_targets,
    filter_globs=tuple(raw_filters),
    include_artifact_deps=bool(raw_job.get("include_artifact_deps", False)),
    tool_deps=tool_deps,
    produces_tool=produces_tool,
    timeout_minutes=raw_timeout,
    fetch_depth=_parse_optional_fetch_depth(job_id, raw_job.get("fetch_depth")),
    tier=raw_tier,
    pr_only=bool(raw_job.get("pr_only", False)),
    env=_parse_job_env(job_id, raw_job.get("env")),
  )


def _resolve_job_targets(
  job_id: str,
  raw_targets: list[str],
  known_targets: dict[str, TargetNode],
) -> tuple[str, ...]:
  if not raw_targets:
    return ()
  if raw_targets == ["*"]:
    return tuple(known_targets)
  resolved: list[str] = []
  for target_id in raw_targets:
    if target_id not in known_targets:
      message = f"Job '{job_id}' references unknown target '{target_id}'"
      raise ValueError(message)
    if target_id not in resolved:
      resolved.append(target_id)
  return tuple(resolved)


def _resolve_job_toolchains(
  job_id: str,
  names: list[str],
  has_tool_deps: bool,
  context: _ParseContext,
) -> tuple[ToolchainSpec, ...]:
  if not names and not has_tool_deps:
    message = f"Job '{job_id}' must declare at least one toolchain or tool_deps binary"
    raise ValueError(message)
  resolved: list[ToolchainSpec] = []
  for name in names:
    if name not in context.toolchains:
      message = f"Job '{job_id}' references unknown toolchain '{name}'"
      raise ValueError(message)
    context.used_toolchains.add(name)
    resolved.append(context.toolchains[name])
  return tuple(resolved)


def _expand_job_paths(raw_paths: list[str], context: _ParseContext) -> tuple[str, ...]:
  expanded: list[str] = []
  seen: set[str] = set()
  for entry in raw_paths:
    if entry.startswith("@"):
      group_name = entry[1:]
      if group_name not in context.path_groups:
        message = f"Unknown path group '{entry}'"
        raise ValueError(message)
      context.used_groups.add(group_name)
      candidates = context.path_groups[group_name]
    else:
      candidates = (entry,)
    for candidate in candidates:
      validate_pattern_exists(candidate, context.repo_root)
      if candidate not in seen:
        seen.add(candidate)
        expanded.append(candidate)
  return tuple(expanded)


def _parse_optional_fetch_depth(job_id: str, raw_fetch_depth: object) -> int | None:
  if raw_fetch_depth is None:
    return None
  if (
    isinstance(raw_fetch_depth, bool) or not isinstance(raw_fetch_depth, int) or raw_fetch_depth < 0
  ):
    message = f"Job '{job_id}' fetch_depth must be a non-negative integer (got {raw_fetch_depth!r})"
    raise ValueError(message)
  return raw_fetch_depth


def _parse_job_env(job_id: str, raw_env: object) -> dict[str, str]:
  if raw_env is None:
    return {}
  entries = cast("dict[object, object]", raw_env) if isinstance(raw_env, dict) else None
  if entries is None or any(
    not isinstance(k, str) or not k or not isinstance(v, str) for k, v in entries.items()
  ):
    message = f"Job '{job_id}' env entries must map non-empty strings to strings (got {raw_env!r})"
    raise ValueError(message)
  return {cast("str", k): cast("str", v) for k, v in entries.items()}


def _check_unused_context_entries(context: _ParseContext, config_name: str) -> None:
  unused_toolchains = sorted(set(context.toolchains) - context.used_toolchains)
  if unused_toolchains:
    message = f"Unused toolchains in {config_name}: {', '.join(unused_toolchains)}"
    raise ValueError(message)

  unused_groups = sorted(set(context.path_groups) - context.used_groups)
  if unused_groups:
    message = f"Unused path_groups in {config_name}: {', '.join(unused_groups)}"
    raise ValueError(message)


def _validate_job_and_tool_dag(
  jobs: tuple[JobSpec, ...],
  targets: dict[str, TargetNode],
) -> None:
  by_id, producers = _index_jobs_and_producers(jobs)

  graph: dict[str, set[str]] = {}
  for job in jobs:
    for dep in job.needs:
      if dep not in by_id:
        message = f"Job '{job.id}' depends on unknown job '{dep}'"
        raise ValueError(message)
    graph[job.id] = set(job.needs)

  try:
    tuple(graphlib.TopologicalSorter(graph).static_order())
  except graphlib.CycleError as error:
    message = f"Cycle detected in CI job graph: {error}"
    raise ValueError(message) from error

  for job in jobs:
    ancestors = _collect_job_ancestors(job.id, graph)
    _validate_job_tool_deps(job, ancestors, producers, by_id, targets)


def _index_jobs_and_producers(
  jobs: tuple[JobSpec, ...],
) -> tuple[dict[str, JobSpec], dict[str, str]]:
  by_id: dict[str, JobSpec] = {}
  producers: dict[str, str] = {}
  for job in jobs:
    if job.id in by_id:
      message = f"Duplicate job id '{job.id}'"
      raise ValueError(message)
    by_id[job.id] = job
    if job.produces_tool is not None:
      if job.produces_tool not in SUPPORTED_PREBUILT_TOOLS:
        message = f"Job '{job.id}' declares unsupported produces_tool '{job.produces_tool}'"
        raise ValueError(message)
      if job.produces_tool in producers:
        previous = producers[job.produces_tool]
        message = (
          f"Duplicate produces_tool '{job.produces_tool}' across jobs '{previous}' and '{job.id}'"
        )
        raise ValueError(message)
      producers[job.produces_tool] = job.id
  return by_id, producers


def _validate_job_tool_deps(
  job: JobSpec,
  ancestors: set[str],
  producers: dict[str, str],
  by_id: dict[str, JobSpec],
  targets: dict[str, TargetNode],
) -> None:
  if not job.toolchains and not any(tool_id in producers for tool_id in job.tool_deps):
    message = f"Job '{job.id}' has empty toolchains without a prebuilt tool_deps producer"
    raise ValueError(message)
  for tool_id in job.tool_deps:
    if targets:
      target_node = targets.get(tool_id)
      if target_node is None or target_node.stratum != "s0":
        message = f"Job '{job.id}' declares unknown or non-S0 tool_deps '{tool_id}'"
        raise ValueError(message)
    producer_job = producers.get(tool_id)
    if producer_job is not None:
      if producer_job not in ancestors:
        message = (
          f"Job '{job.id}' declares tool_deps '{tool_id}' without depending on its producer job"
        )
        raise ValueError(message)
      if job.os_matrix and not by_id[producer_job].os_matrix:
        message = (
          f"os_matrix job '{job.id}' depends on non-os_matrix produces_tool job '{producer_job}'"
        )
        raise ValueError(message)
    elif not targets:
      message = (
        f"Job '{job.id}' declares tool_deps '{tool_id}' without depending on its producer job"
      )
      raise ValueError(message)


def _collect_job_ancestors(job_id: str, graph: dict[str, set[str]]) -> set[str]:
  visited: set[str] = set()
  stack = list(graph.get(job_id, ()))
  while stack:
    current = stack.pop()
    if current not in visited:
      visited.add(current)
      stack.extend(graph.get(current, ()))
  return visited


def _parse_matrix_os(raw_matrix: list[dict[str, str]]) -> tuple[MatrixOs, ...]:
  if not raw_matrix:
    message = "matrix_os must declare at least one runner platform"
    raise ValueError(message)
  entries: list[MatrixOs] = []
  seen_ids: set[str] = set()
  for item in raw_matrix:
    os_runner = item["os"]
    os_id = item.get("id") or os_runner.split("-", 1)[0]
    if os_id in seen_ids:
      message = f"Duplicate matrix_os id '{os_id}'"
      raise ValueError(message)
    seen_ids.add(os_id)
    entries.append(MatrixOs(id=os_id, name=item["name"], os=os_runner))
  return tuple(entries)


def _validate_glob_syntax_only(pattern: str) -> None:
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


def _is_non_canonical_path(pattern: str) -> bool:
  return (
    not pattern
    or pattern.startswith(("./", "/"))
    or pattern.endswith("/")
    or "\\" in pattern
    or "//" in pattern
  )


def _validate_root_linter_config_triggers(
  jobs: tuple[JobSpec, ...],
  always_trigger: tuple[str, ...],
  repo_root: Path,
) -> None:
  by_id = {job.id: job for job in jobs}
  always_set = set(always_trigger)
  for config_file, expected_owners in ROOT_LINTER_CONFIG_OWNERS.items():
    if config_file in always_set or not (repo_root / config_file).is_file():
      continue
    for owner_id in expected_owners:
      owner_job = by_id.get(owner_id)
      if owner_job is not None and config_file not in owner_job.paths:
        message = (
          f"Root linter config '{config_file}' must be listed in '{owner_id}.paths' "
          "or always_trigger_paths"
        )
        raise ValueError(message)

  check_thresholds = by_id.get("check-thresholds")
  threshold_covered = (
    always_set | set(check_thresholds.paths)
    if check_thresholds is not None
    else always_set | {pattern for job in jobs for pattern in job.paths}
  )
  target_desc = (
    "'check-thresholds.paths' or always_trigger_paths"
    if check_thresholds is not None
    else "always_trigger_paths or a job's paths"
  )
  for threshold_file in _collect_tarski_threshold_files(repo_root):
    if (repo_root / threshold_file).is_file() and threshold_file not in threshold_covered:
      message = (
        f"Threshold config '{threshold_file}' from tarski.toml must be covered by {target_desc}"
      )
      raise ValueError(message)


def _collect_tarski_threshold_files(repo_root: Path) -> tuple[str, ...]:
  tarski_path = repo_root / "tarski.toml"
  if not tarski_path.is_file():
    return ()
  tarski_document = load_toml_object(tarski_path.read_text(encoding="utf-8"))
  raw_thresholds = tarski_document.get("thresholds", ())
  if not isinstance(raw_thresholds, Sequence) or isinstance(raw_thresholds, (str, bytes)):
    return ()
  return tuple(
    str(cast("Mapping[str, object]", entry)["file"])
    for entry in cast("Sequence[object]", raw_thresholds)
    if isinstance(entry, Mapping) and "file" in entry
  )
