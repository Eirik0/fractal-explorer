"""Static graph and bilateral contract validators for `.github/ci.toml`."""

import graphlib
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import cast

from tools.ci.decoders import load_toml_object
from tools.ci.schema import (
  SUPPORTED_PREBUILT_TOOLS,
  CacheWarmCacheSpec,
  CacheWarmConfig,
  CacheWarmJobSpec,
  ExpandedLaneLeg,
  JobSpec,
  LaneSpec,
  MatrixOs,
  expand_lanes,
)
from tools.ci.targets import TargetNode, validate_pattern_exists


WILDCARD_CHARS = frozenset("*?[")
GITHUB_WORKSPACE_PREFIX = "${{ github.workspace }}/"
ROOT_LINTER_CONFIG_OWNERS: dict[str, tuple[str, ...]] = {
  ".clippy.toml": ("check-lint-rust", "check-lint-wasm", "check-tarski"),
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


def validate_jobs_and_tools(
  jobs: tuple[JobSpec, ...],
  targets: dict[str, TargetNode],
) -> dict[str, str]:
  """Validate unique job IDs, local `job_deps` DAG, and `produces_tool`/`tool_deps` contracts."""
  producers = _index_producers(jobs)
  for job in jobs:
    _validate_job_tool_deps(job, producers, targets)
  _validate_job_deps(jobs, producers)
  return producers


def validate_lanes(
  lanes: tuple[LaneSpec, ...],
  jobs: tuple[JobSpec, ...],
  matrix_os: tuple[MatrixOs, ...],
  producers: dict[str, str],
) -> None:
  """Validate lane partitioning, producer/consumer homogeneity, and acyclic lane DAG."""
  jobs_by_id = {job.id: job for job in jobs}
  emoji_by_lane_id: dict[str, str] = {}
  scheduled_jobs: set[str] = set()

  for lane in lanes:
    previous_emoji = emoji_by_lane_id.setdefault(lane.id, lane.emoji)
    if previous_emoji != lane.emoji:
      message = (
        f"Lane '{lane.id}' declares conflicting emojis {previous_emoji!r} and {lane.emoji!r}"
      )
      raise ValueError(message)
    _validate_lane_checks(lane, jobs_by_id, producers)
    scheduled_jobs.update(lane.checks)

  orphans = sorted(set(jobs_by_id) - scheduled_jobs)
  if orphans:
    message = f"Checks not assigned to any [[lanes]] entry: {', '.join(orphans)}"
    raise ValueError(message)

  legs = expand_lanes(lanes, jobs, matrix_os)
  seen_runner_checks: set[tuple[str, str]] = set()
  for leg in legs:
    for check_id in leg.lane.checks:
      pair = (leg.runner.id, check_id)
      if pair in seen_runner_checks:
        message = f"Check '{check_id}' is scheduled more than once on runner '{leg.runner.id}'"
        raise ValueError(message)
      seen_runner_checks.add(pair)

  _validate_lane_dag(legs)


def validate_cache_warm(
  cache_warm: CacheWarmConfig,
  env: Mapping[str, str],
  repo_root: Path,
) -> None:
  """Validate declarative `[cache_warm]` jobs, env references, and `hashFiles` push-path parity."""
  if not cache_warm.branches:
    message = "cache_warm.branches must declare at least one branch"
    raise ValueError(message)
  if not cache_warm.paths:
    message = "cache_warm.paths must declare at least one push path filter"
    raise ValueError(message)
  for pattern in cache_warm.paths:
    validate_pattern_exists(pattern, repo_root)

  declared_env_keys = set(cache_warm.env_keys)
  for env_key in cache_warm.env_keys:
    if env_key not in env:
      message = f"cache_warm.env references unknown top-level env key '{env_key}'"
      raise ValueError(message)

  seen_job_ids: set[str] = set()
  all_hash_patterns: list[str] = []
  for job in cache_warm.jobs:
    if job.id in seen_job_ids:
      message = f"Duplicate cache_warm job id '{job.id}'"
      raise ValueError(message)
    seen_job_ids.add(job.id)
    all_hash_patterns.extend(_validate_cache_warm_job(job, declared_env_keys, env, repo_root))

  _validate_cache_warm_push_paths(all_hash_patterns, cache_warm.paths)


def validate_root_linter_config_triggers(
  jobs: tuple[JobSpec, ...],
  always_trigger: tuple[str, ...],
  repo_root: Path,
) -> None:
  """Verify every root linter config and `tarski.toml` threshold file triggers its owning check."""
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


def _index_producers(jobs: tuple[JobSpec, ...]) -> dict[str, str]:
  seen_job_ids: set[str] = set()
  producers: dict[str, str] = {}
  for job in jobs:
    if job.id in seen_job_ids:
      message = f"Duplicate job id '{job.id}'"
      raise ValueError(message)
    seen_job_ids.add(job.id)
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
  return producers


def _validate_job_tool_deps(
  job: JobSpec,
  producers: dict[str, str],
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
    elif tool_id not in producers:
      message = f"Job '{job.id}' declares tool_deps '{tool_id}' without a produces_tool producer"
      raise ValueError(message)


def _validate_job_deps(jobs: tuple[JobSpec, ...], producers: Mapping[str, str]) -> None:
  jobs_by_id = {job.id: job for job in jobs}
  dep_graph: dict[str, set[str]] = {}
  for job in jobs:
    local_deps: set[str] = set()
    for dep_id in job.job_deps:
      if dep_id == job.id:
        message = f"Job '{job.id}' cannot list itself in job_deps"
        raise ValueError(message)
      dep_job = jobs_by_id.get(dep_id)
      if dep_job is None:
        message = f"Job '{job.id}' references unknown job_deps '{dep_id}'"
        raise ValueError(message)
      if dep_job.tier != job.tier:
        message = (
          f"Job '{job.id}' (tier '{job.tier}') cannot declare job_deps '{dep_id}' "
          f"(tier '{dep_job.tier}')"
        )
        raise ValueError(message)
      local_deps.add(dep_id)
    for tool_id in job.tool_deps:
      producer_id = producers.get(tool_id)
      if (
        producer_id is not None
        and producer_id != job.id
        and jobs_by_id[producer_id].tier == job.tier
      ):
        local_deps.add(producer_id)
    dep_graph[job.id] = local_deps
  try:
    tuple(graphlib.TopologicalSorter(dep_graph).static_order())
  except graphlib.CycleError as error:
    message = f"Cycle detected in CI job_deps graph: {error}"
    raise ValueError(message) from error


def _validate_lane_checks(
  lane: LaneSpec,
  jobs_by_id: dict[str, JobSpec],
  producers: dict[str, str],
) -> None:
  lane_checks = frozenset(lane.checks)
  for check_id in lane.checks:
    if check_id not in jobs_by_id:
      message = f"Lane '{lane.id}' references unknown check '{check_id}'"
      raise ValueError(message)

  _validate_lane_shards(lane, jobs_by_id)

  for check_id in lane.checks:
    for tool_id in jobs_by_id[check_id].tool_deps:
      producer_id = producers.get(tool_id)
      if producer_id is not None and producer_id in lane_checks:
        message = (
          f"Lane '{lane.id}' cannot mix '{tool_id}' producer '{producer_id}' "
          f"with consumer '{check_id}'; split them into separate lanes"
        )
        raise ValueError(message)

  for tool_id in producers:
    consumers = [check_id for check_id in lane.checks if tool_id in jobs_by_id[check_id].tool_deps]
    if consumers and len(consumers) < len(lane.checks):
      non_consumers = [check_id for check_id in lane.checks if check_id not in consumers]
      message = (
        f"Lane '{lane.id}' mixes '{tool_id}' consumer(s) {consumers} with "
        f"non-consumer(s) {non_consumers}; split them into separate lanes"
      )
      raise ValueError(message)


def _validate_lane_shards(lane: LaneSpec, jobs_by_id: Mapping[str, JobSpec]) -> None:
  if lane.shards > 1 and any(
    jobs_by_id[check_id].produces_tool is not None for check_id in lane.checks
  ):
    message = f"Lane '{lane.id}' cannot declare shards = {lane.shards} on a produces_tool lane"
    raise ValueError(message)

  references_shard = any("matrix.shard" in value for value in lane.env.values())
  if lane.shards > 1 and not references_shard:
    message = (
      f"Lane '{lane.id}' declares shards = {lane.shards} without wiring "
      "'${{ matrix.shard }}' in lane env"
    )
    raise ValueError(message)
  if lane.shards == 1 and references_shard:
    message = f"Lane '{lane.id}' references 'matrix.shard' in env without declaring shards > 1"
    raise ValueError(message)


def _validate_lane_dag(legs: tuple[ExpandedLaneLeg, ...]) -> None:
  leg_graph = {leg.yaml_id: {gate.dep_yaml_id for gate in leg.dep_gates} for leg in legs}
  try:
    tuple(graphlib.TopologicalSorter(leg_graph).static_order())
  except graphlib.CycleError as error:
    message = f"Cycle detected in CI lane graph: {error}"
    raise ValueError(message) from error


def _validate_cache_warm_job(
  job: CacheWarmJobSpec,
  declared_env_keys: set[str],
  top_env: Mapping[str, str],
  repo_root: Path,
) -> list[str]:
  if not job.toolchains and not job.caches:
    message = f"cache_warm job '{job.id}' must declare at least one toolchains or caches entry"
    raise ValueError(message)

  seen_cache_ids: set[str] = set()
  hash_patterns: list[str] = []
  for toolchain in job.toolchains:
    _validate_cache_warm_env_refs(
      f"cache_warm job '{job.id}' toolchain '{toolchain.id}'",
      tuple(toolchain.with_args.values()),
      declared_env_keys,
      top_env,
    )
    hash_patterns.extend(_collect_action_hash_patterns(toolchain.uses, repo_root))

  for cache in job.caches:
    if cache.id in seen_cache_ids:
      message = f"Duplicate cache_warm cache id '{cache.id}' in job '{job.id}'"
      raise ValueError(message)
    seen_cache_ids.add(cache.id)
    hash_patterns.extend(
      _validate_cache_warm_cache_entry(job.id, cache, declared_env_keys, top_env)
    )
  return hash_patterns


def _validate_cache_warm_cache_entry(
  job_id: str,
  cache: CacheWarmCacheSpec,
  declared_env_keys: set[str],
  top_env: Mapping[str, str],
) -> tuple[str, ...]:
  cache_path = cache.toolchain.with_args.get("path", "").strip()
  cache_key = cache.toolchain.with_args.get("key", "").strip()
  if not cache_path or not cache_key:
    message = (
      f"cache_warm job '{job_id}' cache '{cache.id}' toolchain '{cache.toolchain.id}' "
      "must declare non-empty 'path' and 'key'"
    )
    raise ValueError(message)

  cached_paths = {line.strip() for line in cache_path.splitlines() if line.strip()}
  for env_name, env_value in cache.env.items():
    if env_value.startswith(GITHUB_WORKSPACE_PREFIX):
      subpath = env_value.removeprefix(GITHUB_WORKSPACE_PREFIX)
      if subpath not in cached_paths:
        message = (
          f"cache_warm job '{job_id}' cache '{cache.id}' env '{env_name}' path '{subpath}' "
          f"must match toolchain '{cache.toolchain.id}' cache path {sorted(cached_paths)}"
        )
        raise ValueError(message)

  texts = [
    *cache.toolchain.with_args.values(),
    *(value for setup in cache.setup_toolchains for value in setup.with_args.values()),
    *cache.env.values(),
    *cache.run,
  ]
  _validate_cache_warm_env_refs(
    f"cache_warm job '{job_id}' cache '{cache.id}'",
    texts,
    declared_env_keys,
    top_env,
  )
  return _extract_hash_files_patterns(cache_key)


def _collect_action_hash_patterns(uses: str, repo_root: Path) -> tuple[str, ...]:
  if not uses.startswith("$/"):
    return ()
  action_file = repo_root / uses.removeprefix("$/") / "action.yaml"
  if not action_file.is_file():
    return ()
  return _extract_hash_files_patterns(action_file.read_text(encoding="utf-8"))


def _validate_cache_warm_push_paths(
  hash_patterns: Sequence[str],
  push_paths: tuple[str, ...],
) -> None:
  for hash_pattern in hash_patterns:
    if hash_pattern.startswith("!"):
      continue
    if not _is_covered_by_push_paths(hash_pattern, push_paths):
      message = (
        f"cache_warm hashFiles input '{hash_pattern}' is not covered by cache_warm.paths "
        f"{list(push_paths)}"
      )
      raise ValueError(message)


def _is_covered_by_push_paths(hash_pattern: str, push_paths: tuple[str, ...]) -> bool:
  if hash_pattern in push_paths:
    return True
  probes = _expand_glob_probes(hash_pattern)
  return bool(probes) and all(
    any(PurePosixPath(probe).full_match(push_pattern) for push_pattern in push_paths)
    for probe in probes
  )


def _expand_glob_probes(pattern: str) -> tuple[str, ...]:
  segments = pattern.split("/")
  candidates: list[tuple[str, ...]] = [()]
  last_index = len(segments) - 1
  for index, segment in enumerate(segments):
    if segment == "**":
      variants: tuple[tuple[str, ...], ...] = (
        (("__probe__",), ("__dir__", "__probe__"))
        if index == last_index
        else ((), ("__probe__",), ("__dir__", "__probe__"))
      )
      candidates = [(*prefix, *suffix) for prefix in candidates for suffix in variants]
    else:
      materialized = _materialize_glob_segment(segment)
      candidates = [(*prefix, materialized) for prefix in candidates]
  return tuple(dict.fromkeys("/".join(parts) for parts in candidates if parts))


def _materialize_glob_segment(segment: str) -> str:
  if not any(char in segment for char in WILDCARD_CHARS):
    return segment
  out: list[str] = []
  index = 0
  while index < len(segment):
    char = segment[index]
    if char == "*":
      out.append("__probe__")
      index += 1
    elif char == "?":
      out.append("x")
      index += 1
    elif char == "[":
      close = segment.find("]", index + 1)
      if close > index + 1:
        body = segment[index + 1 : close]
        out.append("x" if body.startswith(("!", "^")) else body[0])
        index = close + 1
      else:
        out.append(char)
        index += 1
    else:
      out.append(char)
      index += 1
  return "".join(out)


def _extract_hash_files_patterns(text: str) -> tuple[str, ...]:
  patterns: list[str] = []
  cursor = 0
  marker = "hashFiles("
  while True:
    start = text.find(marker, cursor)
    if start < 0:
      break
    end = text.find(")", start + len(marker))
    if end < 0:
      break
    patterns.extend(_extract_single_quoted_strings(text[start + len(marker) : end]))
    cursor = end + 1
  return tuple(patterns)


def _extract_single_quoted_strings(body: str) -> list[str]:
  items: list[str] = []
  cursor = 0
  while True:
    open_quote = body.find("'", cursor)
    if open_quote < 0:
      break
    close_quote = body.find("'", open_quote + 1)
    if close_quote < 0:
      break
    items.append(body[open_quote + 1 : close_quote])
    cursor = close_quote + 1
  return items


def _validate_cache_warm_env_refs(
  owner_label: str,
  texts: Sequence[str],
  declared_env_keys: set[str],
  top_env: Mapping[str, str],
) -> None:
  for text in texts:
    for env_key in _extract_env_references(text, top_env):
      if env_key not in declared_env_keys:
        message = f"{owner_label} references env '{env_key}' missing from cache_warm.env"
        raise ValueError(message)


def _extract_env_references(text: str, top_env: Mapping[str, str]) -> set[str]:
  found: set[str] = set()
  cursor = 0
  marker = "env."
  while True:
    index = text.find(marker, cursor)
    if index < 0:
      break
    if index == 0 or not (text[index - 1].isalnum() or text[index - 1] == "_"):
      start = index + len(marker)
      end = start
      while end < len(text) and (text[end].isalnum() or text[end] == "_"):
        end += 1
      if end > start:
        found.add(text[start:end])
    cursor = index + len(marker)

  for env_key in top_env:
    if f"${env_key}" in text or f"${{{env_key}}}" in text:
      found.add(env_key)
  return found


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
