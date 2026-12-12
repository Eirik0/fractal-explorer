"""Typed loader and static validator for .github/ci.toml."""

import dataclasses
import graphlib
from pathlib import Path
from typing import cast

from tools.ci.decoders import load_toml_object


REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_CONFIG_PATH = REPO_ROOT / ".github" / "ci.toml"
DEFAULT_JOB_TIMEOUT_MINUTES = 15

WILDCARD_CHARS = frozenset({"*", "?"})
UNSUPPORTED_GLOB_CHARS = frozenset({"[", "]", "{", "}"})


@dataclasses.dataclass(frozen=True)
class ToolchainSpec:
  """Reusable setup action step declared in [toolchains.*]."""

  name: str
  uses: str
  with_args: dict[str, str]
  comment: str | None = None


@dataclasses.dataclass(frozen=True)
class MatrixOs:
  """A runner operating-system entry for cross-platform matrix jobs."""

  name: str
  os: str


@dataclasses.dataclass(frozen=True)
class JobSpec:
  """Declarative specification of a single CI job in the workflow DAG."""

  id: str
  emoji: str
  toolchains: tuple[ToolchainSpec, ...]
  needs: tuple[str, ...]
  os_matrix: bool
  paths: tuple[str, ...]
  step_name: str
  run: tuple[str, ...]
  timeout_minutes: int = DEFAULT_JOB_TIMEOUT_MINUTES
  fetch_depth: int | None = None
  env: dict[str, str] = dataclasses.field(default_factory=dict)


@dataclasses.dataclass(frozen=True)
class CiConfig:
  """Validated top-level CI configuration parsed from .github/ci.toml."""

  name: str
  env: dict[str, str]
  always_trigger_paths: tuple[str, ...]
  matrix_os: tuple[MatrixOs, ...]
  jobs: tuple[JobSpec, ...]


def _is_non_canonical_path(pattern: str) -> bool:
  return (
    not pattern
    or pattern.startswith(("./", "/"))
    or pattern.endswith("/")
    or "\\" in pattern
    or "//" in pattern
  )


def _validate_pattern_exists(pattern: str, repo_root: Path) -> None:
  if _is_non_canonical_path(pattern):
    msg = (
      f"Non-canonical CI path '{pattern}'; must be a repo-relative POSIX path without "
      "'./', '//', or trailing '/'"
    )
    raise ValueError(msg)
  if any(ch in pattern for ch in UNSUPPORTED_GLOB_CHARS):
    msg = f"Unsupported glob syntax in CI path '{pattern}'; only '*', '**', and '?' are supported"
    raise ValueError(msg)
  if not any(ch in pattern for ch in WILDCARD_CHARS):
    if not (repo_root / pattern).is_file():
      msg = f"Configured CI file path '{pattern}' does not exist under {repo_root}"
      raise ValueError(msg)
    return

  prefix_parts: list[str] = []
  for segment in pattern.split("/"):
    if any(ch in segment for ch in WILDCARD_CHARS):
      break
    prefix_parts.append(segment)
  if prefix_parts:
    prefix_rel = "/".join(prefix_parts)
    if not (repo_root / prefix_rel).is_dir():
      msg = f"Configured CI directory prefix '{prefix_rel}' (from '{pattern}') does not exist"
      raise ValueError(msg)


def _parse_toolchain_defs(
  raw_toolchains: dict[str, dict[str, object]],
  repo_root: Path,
) -> dict[str, ToolchainSpec]:
  defs: dict[str, ToolchainSpec] = {}
  for key, entry in raw_toolchains.items():
    uses = str(entry["uses"])
    if uses.startswith("./"):
      msg = (
        f"Toolchain '{key}' action '{uses}' must use GitHub's '$/' self-repository syntax "
        "instead of './'"
      )
      raise ValueError(msg)
    if uses.startswith("$/"):
      action_file = repo_root / uses.removeprefix("$/") / "action.yaml"
      if not action_file.is_file():
        msg = f"Toolchain '{key}' action '{uses}' does not exist at {action_file}"
        raise ValueError(msg)
    raw_with = cast("dict[str, str]", entry.get("with", {}))
    raw_comment = entry.get("comment")
    comment = str(raw_comment) if raw_comment is not None else None
    defs[key] = ToolchainSpec(
      name=str(entry["name"]), uses=uses, with_args=dict(raw_with), comment=comment
    )
  return defs


@dataclasses.dataclass(frozen=True)
class _ParseContext:
  toolchains: dict[str, ToolchainSpec]
  used_toolchains: set[str]
  path_groups: dict[str, tuple[str, ...]]
  used_groups: set[str]
  repo_root: Path


def _expand_job_paths(raw_paths: list[str], ctx: _ParseContext) -> tuple[str, ...]:
  expanded: list[str] = []
  seen: set[str] = set()
  for entry in raw_paths:
    if entry.startswith("@"):
      group_name = entry[1:]
      if group_name not in ctx.path_groups:
        msg = f"Unknown path group '{entry}'"
        raise ValueError(msg)
      ctx.used_groups.add(group_name)
      candidates = ctx.path_groups[group_name]
    else:
      candidates = (entry,)
    for candidate in candidates:
      _validate_pattern_exists(candidate, ctx.repo_root)
      if candidate not in seen:
        seen.add(candidate)
        expanded.append(candidate)
  return tuple(expanded)


def _resolve_job_toolchains(
  job_id: str, names: list[str], ctx: _ParseContext
) -> tuple[ToolchainSpec, ...]:
  if not names:
    msg = f"Job '{job_id}' must declare at least one toolchain"
    raise ValueError(msg)
  resolved: list[ToolchainSpec] = []
  for name in names:
    if name not in ctx.toolchains:
      msg = f"Job '{job_id}' references unknown toolchain '{name}'"
      raise ValueError(msg)
    ctx.used_toolchains.add(name)
    resolved.append(ctx.toolchains[name])
  return tuple(resolved)


def _parse_optional_fetch_depth(job_id: str, raw_fetch_depth: object) -> int | None:
  if raw_fetch_depth is None:
    return None
  if (
    isinstance(raw_fetch_depth, bool) or not isinstance(raw_fetch_depth, int) or raw_fetch_depth < 0
  ):
    msg = f"Job '{job_id}' fetch_depth must be a non-negative integer (got {raw_fetch_depth!r})"
    raise ValueError(msg)
  return raw_fetch_depth


def _parse_job_env(job_id: str, raw_env: object) -> dict[str, str]:
  if raw_env is None:
    return {}
  entries = cast("dict[object, object]", raw_env) if isinstance(raw_env, dict) else None
  if entries is None or any(
    not isinstance(k, str) or not k or not isinstance(v, str) for k, v in entries.items()
  ):
    msg = f"Job '{job_id}' env entries must map non-empty strings to strings (got {raw_env!r})"
    raise ValueError(msg)
  return {cast("str", k): cast("str", v) for k, v in entries.items()}


def _parse_job(raw_job: dict[str, object], ctx: _ParseContext) -> JobSpec:
  job_id = str(raw_job["id"])
  raw_run = cast("list[str]", raw_job["run"])
  raw_paths = cast("list[str]", raw_job["paths"])
  if not raw_run or not raw_paths:
    msg = f"Job '{job_id}' must declare non-empty 'paths' and 'run'"
    raise ValueError(msg)
  raw_timeout = raw_job.get("timeout_minutes", DEFAULT_JOB_TIMEOUT_MINUTES)
  if isinstance(raw_timeout, bool) or not isinstance(raw_timeout, int) or raw_timeout < 1:
    msg = f"Job '{job_id}' timeout_minutes must be a positive integer (got {raw_timeout!r})"
    raise ValueError(msg)
  return JobSpec(
    id=job_id,
    emoji=str(raw_job["emoji"]),
    toolchains=_resolve_job_toolchains(job_id, cast("list[str]", raw_job["toolchains"]), ctx),
    needs=tuple(cast("list[str]", raw_job.get("needs", []))),
    os_matrix=bool(raw_job.get("os_matrix", False)),
    paths=_expand_job_paths(raw_paths, ctx),
    step_name=str(raw_job["step_name"]),
    run=tuple(raw_run),
    timeout_minutes=raw_timeout,
    fetch_depth=_parse_optional_fetch_depth(job_id, raw_job.get("fetch_depth")),
    env=_parse_job_env(job_id, raw_job.get("env")),
  )


def _validate_dag(jobs: tuple[JobSpec, ...]) -> None:
  job_ids: set[str] = set()
  for job in jobs:
    if job.id in job_ids:
      msg = f"Duplicate job id '{job.id}'"
      raise ValueError(msg)
    job_ids.add(job.id)

  graph: dict[str, set[str]] = {}
  for job in jobs:
    for dep in job.needs:
      if dep not in job_ids:
        msg = f"Job '{job.id}' depends on unknown job '{dep}'"
        raise ValueError(msg)
    graph[job.id] = set(job.needs)

  try:
    tuple(graphlib.TopologicalSorter(graph).static_order())
  except graphlib.CycleError as err:
    msg = f"Cycle detected in CI job graph: {err}"
    raise ValueError(msg) from err


def parse_config(
  raw_toml: str,
  *,
  config_name: str = "ci.toml",
  repo_root: Path = REPO_ROOT,
) -> CiConfig:
  """Parse and statically validate CI TOML text against repository paths and DAG rules."""
  raw = load_toml_object(raw_toml)
  raw_toolchains = cast("dict[str, dict[str, object]]", raw["toolchains"])
  raw_groups = cast("dict[str, list[str]]", raw.get("path_groups", {}))
  ctx = _ParseContext(
    toolchains=_parse_toolchain_defs(raw_toolchains, repo_root),
    used_toolchains=set(),
    path_groups={name: tuple(entries) for name, entries in raw_groups.items()},
    used_groups=set(),
    repo_root=repo_root,
  )

  always_trigger = tuple(cast("list[str]", raw["always_trigger_paths"]))
  for pattern in always_trigger:
    _validate_pattern_exists(pattern, repo_root)

  raw_jobs = cast("list[dict[str, object]]", raw["jobs"])
  jobs = tuple(_parse_job(entry, ctx) for entry in raw_jobs)

  unused_toolchains = sorted(set(ctx.toolchains) - ctx.used_toolchains)
  if unused_toolchains:
    msg = f"Unused toolchains in {config_name}: {', '.join(unused_toolchains)}"
    raise ValueError(msg)

  unused_groups = sorted(set(ctx.path_groups) - ctx.used_groups)
  if unused_groups:
    msg = f"Unused path_groups in {config_name}: {', '.join(unused_groups)}"
    raise ValueError(msg)

  _validate_dag(jobs)

  raw_matrix = cast("list[dict[str, str]]", raw["matrix_os"])
  matrix_os = tuple(MatrixOs(name=item["name"], os=item["os"]) for item in raw_matrix)
  raw_env = cast("dict[str, str]", raw["env"])
  return CiConfig(
    name=str(raw["name"]),
    env=dict(raw_env),
    always_trigger_paths=always_trigger,
    matrix_os=matrix_os,
    jobs=jobs,
  )


def load_config(
  config_path: Path = DEFAULT_CONFIG_PATH,
  repo_root: Path = REPO_ROOT,
) -> CiConfig:
  """Load and statically validate .github/ci.toml against repository paths and DAG rules."""
  return parse_config(
    config_path.read_text(encoding="utf-8"), config_name=config_path.name, repo_root=repo_root
  )
