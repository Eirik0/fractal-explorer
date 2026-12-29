"""Leaf schema dataclasses and static per-OS lane-leg IR expansion for `.github/ci.toml`."""

import dataclasses
from collections.abc import Mapping

from tools.ci.targets import TargetNode


DEFAULT_JOB_TIMEOUT_MINUTES = 15
SUPPORTED_PREBUILT_TOOLS = frozenset({"tarski"})


@dataclasses.dataclass(frozen=True)
class ToolchainSpec:
  """Reusable setup action step declared in `[toolchains.*]`."""

  id: str
  name: str
  uses: str
  with_args: dict[str, str]
  comment: str | None = None


@dataclasses.dataclass(frozen=True)
class MatrixOs:
  """A runner operating-system platform declared in `[[matrix_os]]`."""

  id: str
  name: str
  os: str


@dataclasses.dataclass(frozen=True)
class JobSpec:
  """Declarative specification of a fine-grained check node."""

  id: str
  emoji: str
  toolchains: tuple[ToolchainSpec, ...]
  paths: tuple[str, ...]
  step_name: str
  run: tuple[str, ...]
  targets: tuple[str, ...] = ()
  filter_globs: tuple[str, ...] = ()
  include_artifact_deps: bool = False
  job_deps: tuple[str, ...] = ()
  tool_deps: tuple[str, ...] = ()
  produces_tool: str | None = None
  fetch_depth: int | None = None
  tier: str = "check"
  env: dict[str, str] = dataclasses.field(default_factory=dict)


@dataclasses.dataclass(frozen=True)
class LaneSpec:
  """Declarative specification of a coarse GitHub Actions runner lane."""

  id: str
  emoji: str
  runners: tuple[str, ...]
  checks: tuple[str, ...]
  needs: tuple[str, ...] = ()
  timeout_minutes: int = DEFAULT_JOB_TIMEOUT_MINUTES
  pr_only: bool = False
  shards: int = 1
  env: dict[str, str] = dataclasses.field(default_factory=dict)


@dataclasses.dataclass(frozen=True)
class LaneDepGate:
  """Cross-lane dependency edge and the `determine-which-jobs` output controlling bypass."""

  dep_yaml_id: str
  gate_output: str


@dataclasses.dataclass(frozen=True)
class ExpandedLaneLeg:
  """Concrete per-OS GitHub Actions YAML job unrolled from a `LaneSpec`."""

  yaml_id: str
  lane: LaneSpec
  runner: MatrixOs
  dep_gates: tuple[LaneDepGate, ...] = ()


@dataclasses.dataclass(frozen=True)
class CacheWarmCacheSpec:
  """Cache-miss-guarded warming block backed by a `[toolchains.*]` cache definition."""

  id: str
  toolchain: ToolchainSpec
  setup_toolchains: tuple[ToolchainSpec, ...]
  step_name: str
  run: tuple[str, ...]
  env: dict[str, str] = dataclasses.field(default_factory=dict)


@dataclasses.dataclass(frozen=True)
class CacheWarmJobSpec:
  """Declarative job inside `[cache_warm]` compiled into `.github/workflows/cache-warm.yaml`."""

  id: str
  emoji: str
  runners: tuple[str, ...]
  timeout_minutes: int = DEFAULT_JOB_TIMEOUT_MINUTES
  toolchains: tuple[ToolchainSpec, ...] = ()
  caches: tuple[CacheWarmCacheSpec, ...] = ()


@dataclasses.dataclass(frozen=True)
class CacheWarmConfig:
  """Optional `[cache_warm]` table compiled into `.github/workflows/cache-warm.yaml`."""

  name: str
  branches: tuple[str, ...]
  paths: tuple[str, ...]
  env_keys: tuple[str, ...]
  jobs: tuple[CacheWarmJobSpec, ...]


@dataclasses.dataclass(frozen=True)
class CiConfig:
  """Validated top-level CI configuration compiled from `project.toml` and `.github/ci.toml`."""

  name: str
  env: dict[str, str]
  always_trigger_paths: tuple[str, ...]
  matrix_os: tuple[MatrixOs, ...]
  targets: dict[str, TargetNode]
  jobs: tuple[JobSpec, ...]
  lanes: tuple[LaneSpec, ...]
  cache_warm: CacheWarmConfig | None = None


def expand_lane_legs(config: CiConfig) -> tuple[ExpandedLaneLeg, ...]:
  """Expand declarative `[[lanes]]` into concrete static per-OS GitHub Actions YAML jobs."""
  return expand_lanes(config.lanes, config.jobs, config.matrix_os)


def expand_lanes(
  lanes: tuple[LaneSpec, ...],
  jobs: tuple[JobSpec, ...],
  matrix_os: tuple[MatrixOs, ...],
) -> tuple[ExpandedLaneLeg, ...]:
  """Expand raw lanes, checks, and runners into static per-OS YAML legs with transitive gates."""
  primary_runner_id = matrix_os[0].id
  runners_by_id = {runner.id: runner for runner in matrix_os}
  jobs_by_id = {job.id: job for job in jobs}
  lane_runners_by_id = _index_lane_runners(lanes)
  producers = {job.produces_tool: job.id for job in jobs if job.produces_tool is not None}
  producer_legs = _index_producer_legs(lanes, jobs_by_id, primary_runner_id)
  context = _LaneGraphContext(
    lane_runners_by_id=lane_runners_by_id,
    jobs_by_id=jobs_by_id,
    primary_runner_id=primary_runner_id,
    producers=producers,
    producer_legs=producer_legs,
  )

  raw_legs: list[tuple[str, LaneSpec, str]] = []
  direct_explicit: dict[str, tuple[str, ...]] = {}
  for lane in lanes:
    for runner_id in lane.runners:
      yaml_id = _lane_leg_yaml_id(lane.id, runner_id, primary_runner_id)
      if yaml_id in direct_explicit:
        message = f"Duplicate expanded lane job id '{yaml_id}'"
        raise ValueError(message)
      direct_explicit[yaml_id] = _resolve_direct_explicit_deps(lane, runner_id, context)
      raw_legs.append((yaml_id, lane, runner_id))

  legs: list[ExpandedLaneLeg] = []
  for yaml_id, lane, runner_id in raw_legs:
    explicit_ids = _close_transitive_explicit_deps(yaml_id, direct_explicit)
    explicit_gates = {
      dep_id: LaneDepGate(dep_yaml_id=dep_id, gate_output=f"lane-{dep_id}")
      for dep_id in explicit_ids
    }
    tool_gates = _resolve_tool_dep_gates(lane, runner_id, context, explicit_gates)
    legs.append(
      ExpandedLaneLeg(
        yaml_id=yaml_id,
        lane=lane,
        runner=runners_by_id[runner_id],
        dep_gates=(*explicit_gates.values(), *tool_gates),
      )
    )
  return tuple(legs)


@dataclasses.dataclass(frozen=True)
class _LaneGraphContext:
  lane_runners_by_id: dict[str, tuple[str, ...]]
  jobs_by_id: dict[str, JobSpec]
  primary_runner_id: str
  producers: dict[str, str]
  producer_legs: dict[tuple[str, str], str]


def _index_lane_runners(lanes: tuple[LaneSpec, ...]) -> dict[str, tuple[str, ...]]:
  grouped: dict[str, list[str]] = {}
  for lane in lanes:
    bucket = grouped.setdefault(lane.id, [])
    for runner_id in lane.runners:
      if runner_id not in bucket:
        bucket.append(runner_id)
  return {lane_id: tuple(runners) for lane_id, runners in grouped.items()}


def _index_producer_legs(
  lanes: tuple[LaneSpec, ...],
  jobs_by_id: Mapping[str, JobSpec],
  primary_runner_id: str,
) -> dict[tuple[str, str], str]:
  producer_legs: dict[tuple[str, str], str] = {}
  for lane in lanes:
    for runner_id in lane.runners:
      yaml_id = _lane_leg_yaml_id(lane.id, runner_id, primary_runner_id)
      for check_id in lane.checks:
        produced = jobs_by_id[check_id].produces_tool
        if produced is not None:
          producer_legs[(produced, runner_id)] = yaml_id
  return producer_legs


def _resolve_direct_explicit_deps(
  lane: LaneSpec,
  runner_id: str,
  context: _LaneGraphContext,
) -> tuple[str, ...]:
  resolved: list[str] = []
  for dep_id in lane.needs:
    if dep_id not in context.lane_runners_by_id:
      message = f"Lane '{lane.id}' depends on unknown lane '{dep_id}'"
      raise ValueError(message)
    dep_runners = context.lane_runners_by_id[dep_id]
    if runner_id in dep_runners:
      dep_yaml_id = _lane_leg_yaml_id(dep_id, runner_id, context.primary_runner_id)
    elif context.primary_runner_id in dep_runners:
      dep_yaml_id = dep_id
    else:
      message = (
        f"Lane '{lane.id}' runner '{runner_id}' cannot depend on lane '{dep_id}' "
        f"(runners: {list(dep_runners)})"
      )
      raise ValueError(message)
    if dep_yaml_id not in resolved:
      resolved.append(dep_yaml_id)
  return tuple(resolved)


def _close_transitive_explicit_deps(
  start_yaml_id: str,
  direct_explicit: Mapping[str, tuple[str, ...]],
) -> tuple[str, ...]:
  direct = direct_explicit[start_yaml_id]
  ordered: list[str] = []
  seen: set[str] = set()
  queue = list(direct)
  while queue:
    current = queue.pop(0)
    if current in seen:
      continue
    seen.add(current)
    ordered.append(current)
    queue.extend(
      ancestor
      for ancestor in direct_explicit.get(current, ())
      if ancestor != start_yaml_id and ancestor not in seen
    )
  return tuple(ordered)


def _lane_leg_yaml_id(lane_id: str, runner_id: str, primary_runner_id: str) -> str:
  return lane_id if runner_id == primary_runner_id else f"{lane_id}-{runner_id}"


def _resolve_tool_dep_gates(
  lane: LaneSpec,
  runner_id: str,
  context: _LaneGraphContext,
  explicit_gates: Mapping[str, LaneDepGate],
) -> tuple[LaneDepGate, ...]:
  seen_keys: list[tuple[str, str]] = []
  for check_id in lane.checks:
    for tool_id in context.jobs_by_id[check_id].tool_deps:
      if tool_id not in context.producers:
        continue
      producer_yaml_id = context.producer_legs.get((tool_id, runner_id))
      if producer_yaml_id is None:
        message = (
          f"Lane '{lane.id}' on runner '{runner_id}' consumes '{tool_id}' via '{check_id}', "
          f"but no lane produces '{tool_id}' on runner '{runner_id}'"
        )
        raise ValueError(message)
      if producer_yaml_id not in explicit_gates:
        key = (producer_yaml_id, context.producers[tool_id])
        if key not in seen_keys:
          seen_keys.append(key)

  return tuple(
    LaneDepGate(dep_yaml_id=producer_yaml_id, gate_output=producer_job_id)
    for producer_yaml_id, producer_job_id in seen_keys
  )
