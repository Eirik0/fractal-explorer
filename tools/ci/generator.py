"""Deterministic compiler from .github/ci.toml to GitHub Actions workflow YAML files."""

import dataclasses
import json
import shlex
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import TextIO

from tools.ci import config as ci_config, permissions
from tools.ci.config import load_config
from tools.ci.schema import (
  CacheWarmConfig,
  CacheWarmJobSpec,
  CiConfig,
  ExpandedLaneLeg,
  JobSpec,
  MatrixOs,
  ToolchainSpec,
  expand_lane_legs,
)


WORKFLOW_PATH = Path(".github") / "workflows" / "ci.yaml"
CACHE_WARM_WORKFLOW_PATH = Path(".github") / "workflows" / "cache-warm.yaml"
DEFAULT_TEMPLATE_PATH = Path(__file__).resolve().parent / "template.yaml"

HEADER = (
  "# GENERATED FROM .github/ci.toml AND tools/ci/template.yaml - DO NOT EDIT MANUALLY.\n"
  "# Run `just fix` to regenerate and `just check-ci` to verify.\n\n"
)
CACHE_WARM_HEADER = (
  "# GENERATED FROM .github/ci.toml - DO NOT EDIT MANUALLY.\n"
  "# Run `just fix` to regenerate and `just check-ci` to verify.\n\n"
)
YAML_RESERVED_LITERALS = frozenset({"true", "false", "null", "yes", "no", "on", "off", "~"})
YAML_LEADING_INDICATORS = frozenset(",[]{}#&*!|>'\"%@`")
LONG_WITH_ARG_LENGTH = 72


@dataclasses.dataclass(frozen=True)
class BlockScalar:
  """A multiline YAML literal block scalar (`|` or `|-`)."""

  text: str
  chomp: str = ""


@dataclasses.dataclass(frozen=True)
class CommentedScalar:
  """A YAML scalar followed by an inline trailing comment."""

  value: str
  comment: str


CHECKOUT_ACTION = CommentedScalar(
  value="actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
  comment="v7.0.1",
)
SETUP_TARSKI_ACTION = ci_config.SETUP_TARSKI_ACTION

type YamlItem = str | dict[str, YamlValue]
type YamlValue = (
  bool | int | str | BlockScalar | CommentedScalar | list[YamlItem] | dict[str, YamlValue]
)


def main() -> None:
  """CLI entrypoint to generate or verify compiled GitHub Actions workflows."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Generate or verify CI workflow YAML; return 0 on success, 1 on drift/error, or 2 on usage."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  args = list(sys.argv[1:] if argv is None else argv)
  if args not in ([], ["--check"]):
    stderr.write("Usage: python -m tools.ci.generator [--check]\n")
    return 2
  check_only = args == ["--check"]
  try:
    error = check_or_write_workflow(check_only=check_only)
  except (OSError, ValueError) as exc:
    stderr.write(f"{exc}\n")
    return 1
  if error is not None:
    stderr.write(f"{error}\n")
    return 1
  action = "verified" if check_only else "generated"
  stdout.write(f"CI workflows {action}: {WORKFLOW_PATH.as_posix()}\n")
  return 0


def check_or_write_workflow(
  check_only: bool,
  config_path: Path | None = None,
  workflow_path: Path | None = None,
  repo_root: Path | None = None,
  cache_warm_path: Path | None = None,
) -> str | None:
  """Verify or regenerate compiled workflows (`ci.yaml` and optional `cache-warm.yaml`)."""
  resolved_root = ci_config.REPO_ROOT if repo_root is None else repo_root
  resolved_config = ci_config.DEFAULT_CONFIG_PATH if config_path is None else config_path
  resolved_workflow = resolved_root / WORKFLOW_PATH if workflow_path is None else workflow_path
  config = load_config(resolved_config, resolved_root)

  targets: list[tuple[Path, bytes]] = [(resolved_workflow, render_workflow(config).encode("utf-8"))]
  if config.cache_warm is not None:
    resolved_warm = (
      resolved_root / CACHE_WARM_WORKFLOW_PATH if cache_warm_path is None else cache_warm_path
    )
    targets.append((resolved_warm, render_cache_warm_workflow(config).encode("utf-8")))

  for target_path, expected in targets:
    drift_error = _sync_rendered_file(target_path, expected, resolved_config, check_only=check_only)
    if drift_error is not None:
      return drift_error
  return permissions.audit_repo_workflows(resolved_root)


def render_workflow(
  config: CiConfig,
  template_path: Path | None = None,
) -> str:
  """Render `.github/workflows/ci.yaml` with lane-packed static per-OS jobs."""
  resolved_template = DEFAULT_TEMPLATE_PATH if template_path is None else template_path
  template = resolved_template.read_text(encoding="utf-8")
  legs = expand_lane_legs(config)
  jobs_by_id = {job.id: job for job in config.jobs}

  env_block = "\n".join(dump_yaml({"env": dict[str, YamlValue](config.env)}, indent=0))
  outputs_map: dict[str, YamlValue] = {
    **{job.id: f"${{{{ steps.detect.outputs.{job.id} }}}}" for job in config.jobs},
    **{
      f"lane-{leg.yaml_id}": f"${{{{ steps.detect.outputs.lane-{leg.yaml_id} }}}}" for leg in legs
    },
  }
  outputs_block = "\n".join(dump_yaml({"outputs": outputs_map}, indent=4))
  if (
    any("tarski" in job.tool_deps for job in config.jobs)
    and ci_config.RUST_STABLE_TOOLCHAIN_ENV not in config.env
  ):
    message = (
      f"Jobs consuming tool_deps 'tarski' require {ci_config.RUST_STABLE_TOOLCHAIN_ENV} "
      f"from {ci_config.RUST_TOOLCHAIN_PATH}"
    )
    raise ValueError(message)
  jobs_block = "\n\n".join(
    "\n".join(dump_yaml({leg.yaml_id: _build_lane_leg_dict(leg, jobs_by_id)}, indent=2))
    for leg in legs
  )
  gate_needs_items: list[YamlItem] = [leg.yaml_id for leg in legs]
  gate_needs_block = "\n".join(dump_yaml(gate_needs_items, indent=6))

  checkout_ref = f"{_format_scalar(CHECKOUT_ACTION.value)} # {CHECKOUT_ACTION.comment}"
  rendered = (
    template.replace("__CI_NAME__", _format_scalar(config.name))
    .replace("__CI_CHECKOUT_ACTION__", checkout_ref)
    .replace("# __CI_ENV__", env_block)
    .replace("    # __CI_OUTPUTS__", outputs_block)
    .replace("  # __CI_JOBS__", jobs_block)
    .replace("      # __CI_GATE_NEEDS__", gate_needs_block)
  )
  return HEADER + rendered


def render_cache_warm_workflow(config: CiConfig) -> str:
  """Render `.github/workflows/cache-warm.yaml` from `[cache_warm]` in `.github/ci.toml`."""
  if config.cache_warm is None:
    message = "Cannot render cache-warm workflow when [cache_warm] is not configured"
    raise ValueError(message)
  cache_warm = config.cache_warm
  runners_by_id = {runner.id: runner for runner in config.matrix_os}

  sections: list[str] = [
    f"name: {_format_scalar(cache_warm.name)}",
    _render_cache_warm_triggers(cache_warm),
    "\n".join(dump_yaml({"permissions": {"contents": "read"}}, indent=0)),
    "\n".join(
      dump_yaml({"concurrency": {"group": "cache-warm", "cancel-in-progress": False}}, indent=0)
    ),
    "\n".join(dump_yaml({"defaults": {"run": {"shell": "bash"}}}, indent=0)),
  ]
  if cache_warm.env_keys:
    warm_env: dict[str, YamlValue] = {key: config.env[key] for key in cache_warm.env_keys}
    sections.append("\n".join(dump_yaml({"env": warm_env}, indent=0)))

  jobs_rendered = "\n\n".join(
    "\n".join(dump_yaml({job.id: _build_cache_warm_job_dict(job, runners_by_id)}, indent=2))
    for job in cache_warm.jobs
  )
  sections.append(f"jobs:\n{jobs_rendered}")
  return CACHE_WARM_HEADER + "\n\n".join(sections) + "\n"


def dump_yaml(node: dict[str, YamlValue] | list[YamlItem], indent: int = 0) -> list[str]:
  """Serialize nested dicts, lists, and block scalars into 2-space YAML lines."""
  if isinstance(node, dict):
    return _dump_mapping(node, indent)
  return _dump_sequence(node, indent)


def _sync_rendered_file(
  target_path: Path,
  expected: bytes,
  config_path: Path,
  *,
  check_only: bool,
) -> str | None:
  if check_only:
    if not target_path.is_file():
      return f"{target_path} does not exist; run `just fix` to generate it."
    if target_path.read_bytes() != expected:
      return f"{target_path} is out of date with {config_path}; run `just fix` to regenerate it."
    return None
  target_path.write_bytes(expected)
  return None


def _render_cache_warm_triggers(cache_warm: CacheWarmConfig) -> str:
  branches_literal = ", ".join(_format_scalar(branch) for branch in cache_warm.branches)
  path_lines = dump_yaml(list(cache_warm.paths), indent=6)
  return "\n".join(
    [
      "on:",
      "  push:",
      f"    branches: [{branches_literal}]",
      "    paths:",
      *path_lines,
      "  workflow_dispatch:",
    ]
  )


def _build_cache_warm_job_dict(
  job: CacheWarmJobSpec,
  runners_by_id: dict[str, MatrixOs],
) -> dict[str, YamlValue]:
  if len(job.runners) == 1:
    runner = runners_by_id[job.runners[0]]
    spec: dict[str, YamlValue] = {
      "name": f"{job.emoji} {job.id} / {runner.name}",
      "runs-on": runner.os,
      "timeout-minutes": job.timeout_minutes,
    }
  else:
    include_rows: list[YamlItem] = [
      {"name": runners_by_id[runner_id].name, "os": runners_by_id[runner_id].os}
      for runner_id in job.runners
    ]
    spec = {
      "name": f"{job.emoji} {job.id} / ${{{{ matrix.name }}}}",
      "runs-on": "${{ matrix.os }}",
      "timeout-minutes": job.timeout_minutes,
      "strategy": {
        "fail-fast": False,
        "matrix": {"include": include_rows},
      },
    }

  steps: list[YamlItem] = [_build_checkout_step(())]
  steps.extend(_build_toolchain_step(toolchain) for toolchain in job.toolchains)

  for cache in job.caches:
    steps.append(_build_toolchain_step(cache.toolchain, step_id=cache.id))
    miss_condition = f"steps.{cache.id}.outputs.cache-hit != 'true'"
    steps.extend(
      _build_toolchain_step(setup, if_condition=miss_condition) for setup in cache.setup_toolchains
    )
    run_step: dict[str, YamlValue] = {"name": cache.step_name, "if": miss_condition}
    if cache.env:
      run_step["env"] = dict[str, YamlValue](cache.env)
    run_step["run"] = BlockScalar("\n".join(cache.run))
    steps.append(run_step)

  spec["steps"] = steps
  return spec


def _build_lane_leg_dict(
  leg: ExpandedLaneLeg,
  jobs_by_id: dict[str, JobSpec],
) -> dict[str, YamlValue]:
  lane = leg.lane
  checks = tuple(jobs_by_id[check_id] for check_id in lane.checks)
  needs, if_expression = _build_lane_needs_and_if(leg)
  job_name = (
    f"{lane.emoji} {lane.id} / {leg.runner.name} (${{{{ matrix.shard }}}})"
    if lane.shards > 1
    else f"{lane.emoji} {lane.id} / {leg.runner.name}"
  )
  spec: dict[str, YamlValue] = {
    "name": job_name,
    "runs-on": leg.runner.os,
    "timeout-minutes": lane.timeout_minutes,
    "needs": needs,
    "if": if_expression,
  }
  if lane.shards > 1:
    spec["strategy"] = {
      "fail-fast": False,
      "matrix": {"shard": [f"{index}/{lane.shards}" for index in range(lane.shards)]},
    }
  lane_env = _build_lane_env(leg, checks)
  if lane_env:
    spec["env"] = lane_env
  spec["steps"] = _build_lane_steps(leg, checks)
  return spec


def _build_lane_needs_and_if(leg: ExpandedLaneLeg) -> tuple[YamlValue, YamlValue]:
  lane_output = f"needs.determine-which-jobs.outputs.lane-{leg.yaml_id} == 'true'"
  if not leg.dep_gates:
    return "determine-which-jobs", lane_output

  needs_yaml: list[YamlItem] = ["determine-which-jobs", *(g.dep_yaml_id for g in leg.dep_gates)]
  conditions = [
    "always()",
    "!cancelled()",
    lane_output,
    *(
      f"(needs.{gate.dep_yaml_id}.result == 'success' || "
      f"needs.determine-which-jobs.outputs.{gate.gate_output} != 'true')"
      for gate in leg.dep_gates
    ),
  ]
  return needs_yaml, BlockScalar(" &&\n".join(conditions))


def _build_lane_env(leg: ExpandedLaneLeg, checks: tuple[JobSpec, ...]) -> dict[str, YamlValue]:
  merged: dict[str, YamlValue] = dict[str, YamlValue](leg.lane.env)
  if any("tarski" in check.tool_deps for check in checks):
    is_windows = leg.runner.os.startswith("windows")
    exe_name = "tarski.exe" if is_windows else "tarski"
    merged["TARSKI_BIN"] = f"tools/tarski/target/debug/{exe_name}"
  return merged


def _build_lane_steps(leg: ExpandedLaneLeg, checks: tuple[JobSpec, ...]) -> list[YamlItem]:
  is_multi_check = len(checks) > 1
  has_tarski_consumer = any("tarski" in check.tool_deps for check in checks)

  steps: list[YamlItem] = [_build_checkout_step(checks)]
  if has_tarski_consumer:
    steps.append(_build_setup_tarski_restore_step())
  steps.extend(_build_toolchain_steps(checks))

  for check in checks:
    steps.append(_build_check_step(check, is_multi_check=is_multi_check))
    if check.produces_tool == "tarski":
      steps.append(_build_save_tarski_step(check.id))

  if is_multi_check:
    steps.append(_build_lane_summary_step(leg, checks))
  return steps


def _build_checkout_step(checks: tuple[JobSpec, ...]) -> dict[str, YamlValue]:
  checkout_with: dict[str, YamlValue] = {}
  depths = [check.fetch_depth for check in checks if check.fetch_depth is not None]
  if depths:
    checkout_with["fetch-depth"] = 0 if 0 in depths else max(depths)
  checkout_with["persist-credentials"] = False
  return {
    "name": "🛒 Checkout repo",
    "uses": CHECKOUT_ACTION,
    "with": checkout_with,
  }


def _build_setup_tarski_restore_step() -> dict[str, YamlValue]:
  return {
    "name": "🏛️ Set up prebuilt tarski",
    "id": "setup-tarski",
    "uses": SETUP_TARSKI_ACTION,
    "with": {"toolchain": ci_config.RUST_STABLE_TOOLCHAIN_EXPRESSION},
  }


def _build_save_tarski_step(producer_id: str) -> dict[str, YamlValue]:
  return {
    "name": "💾 Cache prebuilt tarski binary",
    "id": "save-tarski",
    "if": f"steps.{producer_id}.outcome == 'success'",
    "uses": SETUP_TARSKI_ACTION,
    "with": {"mode": "save"},
  }


def _build_toolchain_steps(checks: tuple[JobSpec, ...]) -> list[YamlItem]:
  toolchains_by_id: dict[str, ToolchainSpec] = {}
  requirers: dict[str, list[str]] = {}
  for check in checks:
    for toolchain in check.toolchains:
      toolchains_by_id.setdefault(toolchain.id, toolchain)
      bucket = requirers.setdefault(toolchain.id, [])
      if check.id not in bucket:
        bucket.append(check.id)

  steps: list[YamlItem] = []
  total_checks = len(checks)
  for toolchain_id, toolchain in toolchains_by_id.items():
    owners = requirers[toolchain_id]
    if_condition = _or_outputs_expression(owners) if len(owners) < total_checks else None
    steps.append(
      _build_toolchain_step(toolchain, step_id=f"setup-{toolchain_id}", if_condition=if_condition)
    )
  return steps


def _build_toolchain_step(
  toolchain: ToolchainSpec,
  *,
  step_id: str | None = None,
  if_condition: str | BlockScalar | None = None,
) -> dict[str, YamlValue]:
  step: dict[str, YamlValue] = {"name": toolchain.name}
  if step_id is not None:
    step["id"] = step_id
  if if_condition is not None:
    step["if"] = if_condition
  step["uses"] = (
    CommentedScalar(toolchain.uses, toolchain.comment)
    if toolchain.comment is not None
    else toolchain.uses
  )
  if toolchain.with_args:
    step["with"] = {
      key: _format_toolchain_with_value(value) for key, value in toolchain.with_args.items()
    }
  return step


def _build_check_step(
  check: JobSpec,
  *,
  is_multi_check: bool,
) -> dict[str, YamlValue]:
  step: dict[str, YamlValue] = {"name": check.step_name}
  if is_multi_check or check.produces_tool is not None:
    step["id"] = check.id

  if is_multi_check:
    conditions: list[str] = [
      "!cancelled()",
      f"needs.determine-which-jobs.outputs.{check.id} == 'true'",
      *(f"steps.setup-{toolchain.id}.outcome == 'success'" for toolchain in check.toolchains),
    ]
    if "tarski" in check.tool_deps:
      conditions.append("steps.setup-tarski.outcome == 'success'")
    step["if"] = BlockScalar(" &&\n".join(conditions))

  if check.env:
    step["env"] = dict[str, YamlValue](check.env)
  step["run"] = BlockScalar("\n".join(check.run))
  return step


def _build_lane_summary_step(
  leg: ExpandedLaneLeg,
  checks: tuple[JobSpec, ...],
) -> dict[str, YamlValue]:
  env_map: dict[str, YamlValue] = {}
  row_lines: list[str] = []
  for check in checks:
    env_key = f"OUTCOME_{check.id.upper().replace('-', '_')}"
    env_map[env_key] = f"${{{{ steps.{check.id}.outcome }}}}"
    row_lines.append(
      "  printf '| %s `%s` | %s |\\n' "
      f'{shlex.quote(check.emoji)} {shlex.quote(check.id)} "$(_badge "${{{env_key}:-skipped}}")"'
    )

  heading_line = (
    "  printf '### %s `%s` / %s\\n' "
    f"{shlex.quote(leg.lane.emoji)} {shlex.quote(leg.yaml_id)} {shlex.quote(leg.runner.name)}"
  )
  script_lines = [
    "_badge() {",
    '  if [ "$1" = "success" ]; then printf \'✅ Passed\'',
    '  elif [ "$1" = "failure" ]; then printf \'❌ Failed\'',
    '  elif [ "$1" = "cancelled" ]; then printf \'⏹️ Cancelled\'',
    "  else printf '⏭️ Skipped'",
    "  fi",
    "}",
    "{",
    heading_line,
    '  echo ""',
    '  echo "| Check | Outcome |"',
    '  echo "| :--- | :--- |"',
    *row_lines,
    '  echo ""',
    '} >> "$GITHUB_STEP_SUMMARY"',
  ]
  return {
    "name": "📋 Summarize lane checks",
    "if": "always()",
    "env": env_map,
    "run": BlockScalar("\n".join(script_lines)),
  }


def _or_outputs_expression(check_ids: Sequence[str]) -> str | BlockScalar:
  terms = [f"needs.determine-which-jobs.outputs.{check_id} == 'true'" for check_id in check_ids]
  if len(terms) == 1:
    return terms[0]
  return BlockScalar(" ||\n".join(terms))


def _format_toolchain_with_value(value: str) -> str | BlockScalar:
  if "\n" in value:
    return BlockScalar(value)
  if len(value) > LONG_WITH_ARG_LENGTH and not _is_yaml_scalar_hazard(value):
    return BlockScalar(value, chomp="-")
  return value


def _dump_sequence(items: list[YamlItem], indent: int) -> list[str]:
  pad = " " * indent
  lines: list[str] = []
  for item in items:
    if isinstance(item, str):
      lines.append(f"{pad}- {_format_scalar(item)}")
    else:
      rendered = _dump_mapping(item, indent + 2)
      lines.append(f"{pad}- {rendered[0].lstrip()}")
      lines.extend(rendered[1:])
  return lines


def _dump_mapping(mapping: dict[str, YamlValue], indent: int) -> list[str]:
  pad = " " * indent
  lines: list[str] = []
  for key, value in mapping.items():
    prefix = f"{pad}{key}:"
    if isinstance(value, bool):
      lines.append(f"{prefix} {'true' if value else 'false'}")
    elif isinstance(value, int):
      lines.append(f"{prefix} {value}")
    elif isinstance(value, str):
      lines.append(f"{prefix} {_format_scalar(value)}")
    elif isinstance(value, CommentedScalar):
      lines.append(f"{prefix} {_format_scalar(value.value)} # {value.comment}")
    elif isinstance(value, BlockScalar):
      lines.append(f"{prefix} |{value.chomp}")
      child_pad = " " * (indent + 2)
      lines.extend(f"{child_pad}{line}" for line in value.text.split("\n"))
    else:
      lines.append(prefix)
      lines.extend(dump_yaml(value, indent + 2))
  return lines


def _format_scalar(value: str) -> str:
  if _is_yaml_scalar_hazard(value):
    return json.dumps(value)
  return value


def _is_yaml_scalar_hazard(value: str) -> bool:
  return (
    not value
    or value.lower() in YAML_RESERVED_LITERALS
    or _is_numeric_literal(value)
    or value[0].isspace()
    or value[-1].isspace()
    or "\r" in value
    or "\n" in value
    or value[0] in YAML_LEADING_INDICATORS
    or value.startswith(("- ", "? ", ": "))
    or ": " in value
    or value.endswith(":")
    or " #" in value
    or "\t#" in value
  )


def _is_numeric_literal(value: str) -> bool:
  body = value[1:] if value.startswith(("+", "-")) else value
  if not body:
    return False
  if body.isascii() and body.isdigit():
    return True
  left, dot, right = body.partition(".")
  return (
    bool(dot and left and right)
    and left.isascii()
    and left.isdigit()
    and right.isascii()
    and right.isdigit()
  )


if __name__ == "__main__":
  main()
