"""Typed loader and TOML parser for `project.toml` Target-DAG and `.github/ci.toml`."""

import dataclasses
from pathlib import Path, PurePosixPath
from typing import cast

from tools.ci.decoders import load_toml_object
from tools.ci.schema import (
  DEFAULT_JOB_TIMEOUT_MINUTES,
  CacheWarmCacheSpec,
  CacheWarmConfig,
  CacheWarmJobSpec,
  CiConfig,
  JobSpec,
  LaneSpec,
  MatrixOs,
  ToolchainSpec,
)
from tools.ci.targets import (
  TargetNode,
  load_project_targets,
  validate_glob_syntax,
  validate_pattern_exists,
)
from tools.ci.validate import (
  validate_cache_warm,
  validate_jobs_and_tools,
  validate_lanes,
  validate_root_linter_config_triggers,
)


REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_CONFIG_PATH = REPO_ROOT / ".github" / "ci.toml"
RUST_TOOLCHAIN_PATH = "rust-toolchain.toml"
RUST_STABLE_TOOLCHAIN_ENV = "RUST_STABLE_TOOLCHAIN"
RUST_STABLE_TOOLCHAIN_EXPRESSION = f"${{{{ env.{RUST_STABLE_TOOLCHAIN_ENV} }}}}"
SETUP_RUST_ACTION = "$/.github/actions/setup-rust"
SETUP_TARSKI_ACTION = "$/.github/actions/setup-tarski"

VALID_JOB_TIERS = frozenset({"check", "deep", "mutants"})
RESERVED_WORKFLOW_JOB_IDS = frozenset({"determine-which-jobs", "ci-gate"})
ALLOWED_JOB_KEYS = frozenset(
  {
    "emoji",
    "env",
    "fetch_depth",
    "filter_globs",
    "id",
    "include_artifact_deps",
    "job_deps",
    "paths",
    "produces_tool",
    "run",
    "step_name",
    "targets",
    "tier",
    "tool_deps",
    "toolchains",
  }
)
ALLOWED_LANE_KEYS = frozenset(
  {"checks", "emoji", "env", "id", "needs", "pr_only", "runners", "shards", "timeout_minutes"}
)
ALLOWED_CACHE_WARM_KEYS = frozenset({"branches", "env", "jobs", "name", "paths"})
ALLOWED_CACHE_WARM_JOB_KEYS = frozenset(
  {"caches", "emoji", "id", "runners", "timeout_minutes", "toolchains"}
)
ALLOWED_CACHE_WARM_CACHE_KEYS = frozenset(
  {"env", "id", "run", "setup_toolchains", "step_name", "toolchain"}
)
LANE_VM_FIELD_HINTS: dict[str, str] = {
  "needs": "use [[lanes]].needs or tool_deps instead",
  "os_matrix": "use [[lanes]].runners instead",
  "pr_only": "move pr_only to [[lanes]]",
  "timeout_minutes": "move timeout_minutes to [[lanes]]",
}


def load_config(
  config_path: Path | None = None,
  repo_root: Path | None = None,
) -> CiConfig:
  """Load and statically validate `.github/ci.toml` and `project.toml` against repository paths."""
  resolved_config = DEFAULT_CONFIG_PATH if config_path is None else config_path
  resolved_root = REPO_ROOT if repo_root is None else repo_root
  return parse_config(
    resolved_config.read_text(encoding="utf-8"),
    config_name=resolved_config.name,
    repo_root=resolved_root,
    config_dir=resolved_config.parent,
  )


def parse_config(
  raw_toml: str,
  *,
  config_name: str = "ci.toml",
  repo_root: Path | None = None,
  project_toml: str | None = None,
  config_dir: Path | None = None,
) -> CiConfig:
  """Parse and statically validate CI TOML text against repository paths and Target-DAG rules."""
  resolved_root = REPO_ROOT if repo_root is None else repo_root
  resolved_dir = resolved_root / ".github" if config_dir is None else config_dir
  raw, included_paths = _merge_included_tables(
    load_toml_object(raw_toml), resolved_dir, config_name, resolved_root
  )
  targets = load_project_targets(resolved_root, project_toml)
  rust_toolchain = _load_rust_toolchain(resolved_root)
  context = _build_parse_context(raw, targets, resolved_root, rust_toolchain)

  always_trigger = tuple(cast("list[str]", raw["always_trigger_paths"]))
  for pattern in always_trigger:
    validate_pattern_exists(pattern, resolved_root)
  for included_path in included_paths:
    if not any(PurePosixPath(included_path).full_match(pattern) for pattern in always_trigger):
      message = f"Included CI manifest '{included_path}' must be covered by always_trigger_paths"
      raise ValueError(message)

  matrix_os = _parse_matrix_os(cast("list[dict[str, str]]", raw["matrix_os"]))
  raw_jobs = cast("list[dict[str, object]]", raw["jobs"])
  jobs = tuple(_parse_job(entry, context) for entry in raw_jobs)

  raw_lanes_object = raw.get("lanes")
  if not isinstance(raw_lanes_object, list) or not raw_lanes_object:
    message = f"{config_name} must declare at least one [[lanes]] entry"
    raise ValueError(message)
  raw_lanes = cast("list[dict[str, object]]", raw_lanes_object)
  known_runners = {runner.id for runner in matrix_os}
  lanes = tuple(_parse_lane(entry, known_runners) for entry in raw_lanes)

  cache_warm = _parse_cache_warm(raw.get("cache_warm"), known_runners, context)
  raw_env = _resolve_env(raw, rust_toolchain, config_name)

  _check_unused_context_entries(context, config_name)
  producers = validate_jobs_and_tools(jobs, targets)
  validate_lanes(lanes, jobs, matrix_os, producers)
  if cache_warm is not None:
    validate_cache_warm(cache_warm, raw_env, resolved_root)
  validate_root_linter_config_triggers(jobs, always_trigger, resolved_root)

  return CiConfig(
    name=str(raw["name"]),
    env=raw_env,
    always_trigger_paths=always_trigger,
    matrix_os=matrix_os,
    targets=targets,
    jobs=jobs,
    lanes=lanes,
    cache_warm=cache_warm,
  )


@dataclasses.dataclass(frozen=True)
class _RustToolchainSpec:
  channel: str
  components: tuple[str, ...] = ()
  targets: tuple[str, ...] = ()


@dataclasses.dataclass(frozen=True)
class _ParseContext:
  toolchains: dict[str, ToolchainSpec]
  used_toolchains: set[str]
  path_groups: dict[str, tuple[str, ...]]
  used_groups: set[str]
  targets: dict[str, TargetNode]
  repo_root: Path


def _merge_included_tables(
  raw: dict[str, object],
  config_dir: Path,
  config_name: str,
  repo_root: Path,
) -> tuple[dict[str, object], tuple[str, ...]]:
  raw_includes = raw.get("includes")
  if raw_includes is None:
    return raw, ()
  if not isinstance(raw_includes, list) or any(
    not isinstance(entry, str) or not entry.strip() for entry in cast("list[object]", raw_includes)
  ):
    message = f"{config_name} 'includes' must be a list of non-empty relative filenames"
    raise ValueError(message)

  merged = dict(raw)
  included_paths: list[str] = []
  resolved_dir = config_dir.resolve()
  resolved_repo_root = repo_root.resolve()
  for relative_name in cast("list[str]", raw_includes):
    candidate = Path(relative_name)
    if candidate.is_absolute() or ".." in candidate.parts:
      message = f"{config_name} include '{relative_name}' must stay inside {config_dir}"
      raise ValueError(message)
    include_path = (resolved_dir / candidate).resolve()
    if (
      not include_path.is_relative_to(resolved_dir)
      or not include_path.is_relative_to(resolved_repo_root)
      or not include_path.is_file()
    ):
      message = f"{config_name} include '{relative_name}' does not exist under {config_dir}"
      raise ValueError(message)
    included_table = load_toml_object(include_path.read_text(encoding="utf-8"))
    if "includes" in included_table:
      message = f"Nested 'includes' are forbidden in '{relative_name}'"
      raise ValueError(message)
    overlap = sorted(set(merged) & set(included_table))
    if overlap:
      keys = ", ".join(overlap)
      message = f"Duplicate top-level key(s) across {config_name} and '{relative_name}': {keys}"
      raise ValueError(message)
    merged.update(included_table)
    included_paths.append(include_path.relative_to(resolved_repo_root).as_posix())
  return merged, tuple(included_paths)


def _load_rust_toolchain(repo_root: Path) -> _RustToolchainSpec | None:
  toolchain_path = repo_root / RUST_TOOLCHAIN_PATH
  if not toolchain_path.is_file():
    return None
  raw = load_toml_object(toolchain_path.read_text(encoding="utf-8"))
  section = raw.get("toolchain")
  table = cast("dict[str, object]", section) if isinstance(section, dict) else None
  if table is None:
    message = f"{RUST_TOOLCHAIN_PATH} must declare a [toolchain] table"
    raise ValueError(message)
  channel = table.get("channel")
  if not isinstance(channel, str) or not channel.strip():
    message = f"{RUST_TOOLCHAIN_PATH} [toolchain].channel must be a non-empty string"
    raise ValueError(message)
  return _RustToolchainSpec(
    channel=channel.strip(),
    components=_parse_rust_toolchain_list(table, "components"),
    targets=_parse_rust_toolchain_list(table, "targets"),
  )


def _parse_rust_toolchain_list(table: dict[str, object], field: str) -> tuple[str, ...]:
  raw_items = table.get(field)
  if raw_items is None:
    return ()
  items = cast("list[object]", raw_items) if isinstance(raw_items, list) else None
  if items is None:
    message = f"{RUST_TOOLCHAIN_PATH} [toolchain].{field} must be a list of non-empty strings"
    raise ValueError(message)
  entries: list[str] = []
  for item in items:
    if not isinstance(item, str) or not item.strip():
      message = f"{RUST_TOOLCHAIN_PATH} [toolchain].{field} must be a list of non-empty strings"
      raise ValueError(message)
    cleaned = item.strip()
    if cleaned not in entries:
      entries.append(cleaned)
  return tuple(entries)


def _resolve_env(
  raw: dict[str, object],
  rust_toolchain: _RustToolchainSpec | None,
  config_name: str,
) -> dict[str, str]:
  env_map = dict(cast("dict[str, str]", raw["env"]))
  if RUST_STABLE_TOOLCHAIN_ENV in env_map:
    message = (
      f"{config_name} must not declare env.{RUST_STABLE_TOOLCHAIN_ENV}; "
      f"it is projected automatically from {RUST_TOOLCHAIN_PATH}"
    )
    raise ValueError(message)
  if rust_toolchain is not None:
    env_map[RUST_STABLE_TOOLCHAIN_ENV] = rust_toolchain.channel
    return dict(sorted(env_map.items()))
  return env_map


def _build_parse_context(
  raw: dict[str, object],
  targets: dict[str, TargetNode],
  repo_root: Path,
  rust_toolchain: _RustToolchainSpec | None,
) -> _ParseContext:
  raw_toolchains = cast("dict[str, dict[str, object]]", raw["toolchains"])
  raw_groups = cast("dict[str, list[str]]", raw.get("path_groups", {}))
  return _ParseContext(
    toolchains=_parse_toolchain_definitions(raw_toolchains, repo_root, rust_toolchain),
    used_toolchains=set(),
    path_groups={name: tuple(entries) for name, entries in raw_groups.items()},
    used_groups=set(),
    targets=targets,
    repo_root=repo_root,
  )


def _parse_toolchain_definitions(
  raw_toolchains: dict[str, dict[str, object]],
  repo_root: Path,
  rust_toolchain: _RustToolchainSpec | None,
) -> dict[str, ToolchainSpec]:
  definitions: dict[str, ToolchainSpec] = {}
  for key, entry in raw_toolchains.items():
    uses = str(entry["uses"])
    _validate_action_uses(f"Toolchain '{key}'", uses, repo_root)
    raw_with = cast("dict[str, str]", entry.get("with", {}))
    with_args = _project_rust_toolchain_args(key, uses, dict(raw_with), rust_toolchain)
    raw_comment = entry.get("comment")
    comment = str(raw_comment) if raw_comment is not None else None
    definitions[key] = ToolchainSpec(
      id=key, name=str(entry["name"]), uses=uses, with_args=with_args, comment=comment
    )
  return definitions


def _project_rust_toolchain_args(
  key: str,
  uses: str,
  with_args: dict[str, str],
  rust_toolchain: _RustToolchainSpec | None,
) -> dict[str, str]:
  if uses == SETUP_RUST_ACTION and not with_args.get("toolchain", "").strip():
    if rust_toolchain is None:
      message = (
        f"Toolchain '{key}' uses '{uses}' without explicit 'toolchain', "
        f"but {RUST_TOOLCHAIN_PATH} is missing"
      )
      raise ValueError(message)
    projected: dict[str, str] = {"toolchain": RUST_STABLE_TOOLCHAIN_EXPRESSION}
    merged_components = _merge_csv_entries(
      with_args.get("components", ""), rust_toolchain.components
    )
    if merged_components:
      projected["components"] = merged_components
    merged_targets = _merge_csv_entries(with_args.get("targets", ""), rust_toolchain.targets)
    if merged_targets:
      projected["targets"] = merged_targets
    extra_args = {
      arg_key: arg_value
      for arg_key, arg_value in with_args.items()
      if arg_key not in {"toolchain", "components", "targets"}
    }
    return {**projected, **extra_args}
  if (
    uses == SETUP_TARSKI_ACTION
    and with_args.get("mode", "restore") != "save"
    and not with_args.get("toolchain", "").strip()
  ):
    if rust_toolchain is None:
      message = (
        f"Toolchain '{key}' uses '{uses}' without explicit 'toolchain', "
        f"but {RUST_TOOLCHAIN_PATH} is missing"
      )
      raise ValueError(message)
    extra_args = {
      arg_key: arg_value for arg_key, arg_value in with_args.items() if arg_key != "toolchain"
    }
    return {"toolchain": RUST_STABLE_TOOLCHAIN_EXPRESSION, **extra_args}
  return with_args


def _merge_csv_entries(explicit_csv: str, default_items: tuple[str, ...]) -> str:
  merged: list[str] = []
  for item in (*explicit_csv.split(","), *default_items):
    cleaned = item.strip()
    if cleaned and cleaned not in merged:
      merged.append(cleaned)
  return ",".join(merged)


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


def _parse_job(raw_job: dict[str, object], context: _ParseContext) -> JobSpec:
  job_id = str(raw_job["id"])
  unknown_keys = sorted(set(raw_job) - ALLOWED_JOB_KEYS)
  if unknown_keys:
    hints = [LANE_VM_FIELD_HINTS[k] for k in unknown_keys if k in LANE_VM_FIELD_HINTS]
    suffix = f" ({'; '.join(hints)})" if hints else ""
    message = f"Job '{job_id}' declares unsupported key(s): {', '.join(unknown_keys)}{suffix}"
    raise ValueError(message)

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
    validate_glob_syntax(pattern)

  raw_produces = raw_job.get("produces_tool")
  produces_tool = str(raw_produces) if raw_produces is not None else None
  toolchain_names = cast("list[str]", raw_job.get("toolchains", []))
  return JobSpec(
    id=job_id,
    emoji=str(raw_job["emoji"]),
    toolchains=_resolve_job_toolchains(job_id, toolchain_names, bool(tool_deps), context),
    paths=_expand_job_paths(raw_paths, context) if raw_paths else (),
    step_name=str(raw_job["step_name"]),
    run=tuple(raw_run),
    targets=resolved_targets,
    filter_globs=tuple(raw_filters),
    include_artifact_deps=bool(raw_job.get("include_artifact_deps", False)),
    job_deps=_parse_unique_items(f"Job '{job_id}'", raw_job, "job_deps", allow_empty=True),
    tool_deps=tool_deps,
    produces_tool=produces_tool,
    fetch_depth=_parse_optional_fetch_depth(job_id, raw_job.get("fetch_depth")),
    tier=raw_tier,
    env=_parse_env_mapping(f"Job '{job_id}'", raw_job.get("env")),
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
  return _resolve_named_toolchains(f"Job '{job_id}'", names, context)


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


def _parse_lane(raw_lane: dict[str, object], known_runners: set[str]) -> LaneSpec:
  lane_id = str(raw_lane["id"])
  if not lane_id or lane_id in RESERVED_WORKFLOW_JOB_IDS:
    message = f"Lane id '{lane_id}' is invalid or reserved"
    raise ValueError(message)
  unknown_keys = sorted(set(raw_lane) - ALLOWED_LANE_KEYS)
  if unknown_keys:
    message = f"Lane '{lane_id}' declares unsupported key(s): {', '.join(unknown_keys)}"
    raise ValueError(message)

  runners = _parse_unique_items(f"Lane '{lane_id}'", raw_lane, "runners", known_runners)
  checks = _parse_unique_items(f"Lane '{lane_id}'", raw_lane, "checks")
  timeout = _parse_positive_int(
    f"Lane '{lane_id}'",
    "timeout_minutes",
    raw_lane.get("timeout_minutes"),
    DEFAULT_JOB_TIMEOUT_MINUTES,
  )
  shards = _parse_positive_int(f"Lane '{lane_id}'", "shards", raw_lane.get("shards"), 1)
  return LaneSpec(
    id=lane_id,
    emoji=str(raw_lane["emoji"]),
    runners=runners,
    checks=checks,
    needs=tuple(cast("list[str]", raw_lane.get("needs", []))),
    timeout_minutes=timeout,
    pr_only=bool(raw_lane.get("pr_only", False)),
    shards=shards,
    env=_parse_env_mapping(f"Lane '{lane_id}'", raw_lane.get("env")),
  )


def _parse_cache_warm(
  raw_cache_warm: object,
  known_runners: set[str],
  context: _ParseContext,
) -> CacheWarmConfig | None:
  if raw_cache_warm is None:
    return None
  table = cast("dict[str, object]", raw_cache_warm) if isinstance(raw_cache_warm, dict) else None
  if table is None:
    message = "cache_warm must be a TOML table"
    raise ValueError(message)
  unknown_keys = sorted(set(table) - ALLOWED_CACHE_WARM_KEYS)
  if unknown_keys:
    message = f"cache_warm declares unsupported key(s): {', '.join(unknown_keys)}"
    raise ValueError(message)

  raw_jobs_object = table.get("jobs")
  if not isinstance(raw_jobs_object, list) or not raw_jobs_object:
    message = "cache_warm must declare at least one [[cache_warm.jobs]] entry"
    raise ValueError(message)
  jobs = tuple(
    _parse_cache_warm_job(entry, known_runners, context)
    for entry in cast("list[dict[str, object]]", raw_jobs_object)
  )
  env_keys = _parse_unique_items("cache_warm", table, "env", allow_empty=True)
  return CacheWarmConfig(
    name=str(table["name"]),
    branches=tuple(cast("list[str]", table.get("branches", []))),
    paths=tuple(cast("list[str]", table.get("paths", []))),
    env_keys=env_keys,
    jobs=jobs,
  )


def _parse_cache_warm_job(
  raw_job: dict[str, object],
  known_runners: set[str],
  context: _ParseContext,
) -> CacheWarmJobSpec:
  job_id = str(raw_job["id"])
  unknown_keys = sorted(set(raw_job) - ALLOWED_CACHE_WARM_JOB_KEYS)
  if unknown_keys:
    message = f"cache_warm job '{job_id}' declares unsupported key(s): {', '.join(unknown_keys)}"
    raise ValueError(message)

  runners = _parse_unique_items(f"cache_warm job '{job_id}'", raw_job, "runners", known_runners)
  timeout = _parse_positive_int(
    f"cache_warm job '{job_id}'",
    "timeout_minutes",
    raw_job.get("timeout_minutes"),
    DEFAULT_JOB_TIMEOUT_MINUTES,
  )
  raw_toolchains = cast("list[str]", raw_job.get("toolchains", []))
  raw_caches = cast("list[dict[str, object]]", raw_job.get("caches", []))
  return CacheWarmJobSpec(
    id=job_id,
    emoji=str(raw_job["emoji"]),
    runners=runners,
    timeout_minutes=timeout,
    toolchains=_resolve_named_toolchains(f"cache_warm job '{job_id}'", raw_toolchains, context),
    caches=tuple(_parse_cache_warm_cache(job_id, cache, context) for cache in raw_caches),
  )


def _parse_cache_warm_cache(
  job_id: str,
  raw_cache: dict[str, object],
  context: _ParseContext,
) -> CacheWarmCacheSpec:
  cache_id = str(raw_cache["id"])
  unknown_keys = sorted(set(raw_cache) - ALLOWED_CACHE_WARM_CACHE_KEYS)
  if unknown_keys:
    message = (
      f"cache_warm job '{job_id}' cache '{cache_id}' declares unsupported key(s): "
      f"{', '.join(unknown_keys)}"
    )
    raise ValueError(message)

  owner_label = f"cache_warm job '{job_id}' cache '{cache_id}'"
  toolchain_name = str(raw_cache["toolchain"])
  toolchain = _resolve_named_toolchains(owner_label, [toolchain_name], context)[0]
  setup_names = cast("list[str]", raw_cache.get("setup_toolchains", []))
  setup_toolchains = _resolve_named_toolchains(owner_label, setup_names, context)
  raw_run = cast("list[str]", raw_cache["run"])
  if not raw_run:
    message = f"{owner_label} must declare non-empty 'run'"
    raise ValueError(message)

  return CacheWarmCacheSpec(
    id=cache_id,
    toolchain=toolchain,
    setup_toolchains=setup_toolchains,
    step_name=str(raw_cache["step_name"]),
    run=tuple(raw_run),
    env=_parse_env_mapping(owner_label, raw_cache.get("env")),
  )


def _resolve_named_toolchains(
  owner_label: str,
  names: list[str],
  context: _ParseContext,
) -> tuple[ToolchainSpec, ...]:
  resolved: list[ToolchainSpec] = []
  for name in names:
    if name not in context.toolchains:
      message = f"{owner_label} references unknown toolchain '{name}'"
      raise ValueError(message)
    context.used_toolchains.add(name)
    resolved.append(context.toolchains[name])
  return tuple(resolved)


def _validate_action_uses(owner_label: str, uses: str, repo_root: Path) -> None:
  if uses.startswith("./"):
    message = (
      f"{owner_label} action '{uses}' must use GitHub's '$/' self-repository syntax instead of './'"
    )
    raise ValueError(message)
  if uses.startswith("$/"):
    action_file = repo_root / uses.removeprefix("$/") / "action.yaml"
    if not action_file.is_file():
      message = f"{owner_label} action '{uses}' does not exist at {action_file}"
      raise ValueError(message)


def _parse_unique_items(
  owner_label: str,
  raw_table: dict[str, object],
  field: str,
  allowed: set[str] | None = None,
  *,
  allow_empty: bool = False,
) -> tuple[str, ...]:
  raw_items = cast("list[str]", raw_table.get(field, []))
  singular = field.removesuffix("s")
  if not raw_items and not allow_empty:
    message = f"{owner_label} must declare at least one {singular} in '{field}'"
    raise ValueError(message)
  seen: set[str] = set()
  for item in raw_items:
    if allowed is not None and item not in allowed:
      message = f"{owner_label} references unknown {singular} '{item}'"
      raise ValueError(message)
    if item in seen:
      message = f"{owner_label} lists duplicate {singular} '{item}'"
      raise ValueError(message)
    seen.add(item)
  return tuple(raw_items)


def _parse_positive_int(
  owner_label: str,
  field_name: str,
  raw_value: object,
  default: int,
) -> int:
  value = default if raw_value is None else raw_value
  if isinstance(value, bool) or not isinstance(value, int) or value < 1:
    message = f"{owner_label} {field_name} must be a positive integer (got {value!r})"
    raise ValueError(message)
  return value


def _parse_env_mapping(owner_label: str, raw_env: object) -> dict[str, str]:
  if raw_env is None:
    return {}
  entries = cast("dict[object, object]", raw_env) if isinstance(raw_env, dict) else None
  if entries is None or any(
    not isinstance(k, str) or not k or not isinstance(v, str) for k, v in entries.items()
  ):
    message = f"{owner_label} env entries must map non-empty strings to strings (got {raw_env!r})"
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
