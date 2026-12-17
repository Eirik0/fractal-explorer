"""Deterministic compiler from .github/ci.toml and template.yaml to .github/workflows/ci.yaml."""

import dataclasses
import json
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import TextIO

from tools.ci.config import (
  DEFAULT_CONFIG_PATH,
  REPO_ROOT,
  CiConfig,
  ExpandedJobLeg,
  JobSpec,
  expand_job_legs,
  load_config,
)


DEFAULT_WORKFLOW_PATH = REPO_ROOT / ".github" / "workflows" / "ci.yaml"
DEFAULT_TEMPLATE_PATH = REPO_ROOT / "tools" / "ci" / "template.yaml"

HEADER = (
  "# GENERATED FROM .github/ci.toml AND tools/ci/template.yaml - DO NOT EDIT MANUALLY.\n"
  "# Run `just fix` to regenerate and `just check-ci` to verify.\n\n"
)
YAML_RESERVED_LITERALS = frozenset({"true", "false", "null", "yes", "no", "on", "off", "~"})
YAML_LEADING_INDICATORS = frozenset(",[]{}#&*!|>'\"%@`")


@dataclasses.dataclass(frozen=True)
class BlockScalar:
  """A multiline YAML literal block scalar (`|`)."""

  text: str


@dataclasses.dataclass(frozen=True)
class CommentedScalar:
  """A YAML scalar followed by an inline trailing comment."""

  value: str
  comment: str


CHECKOUT_ACTION = CommentedScalar(
  value="actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
  comment="v7.0.1",
)
UPLOAD_ARTIFACT_ACTION = CommentedScalar(
  value="actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9",
  comment="v7.0.2",
)
SETUP_TARSKI_ACTION = "$/.github/actions/setup-tarski"

type YamlItem = str | dict[str, YamlValue]
type YamlValue = (
  bool | int | str | BlockScalar | CommentedScalar | list[YamlItem] | dict[str, YamlValue]
)


def main() -> None:
  """CLI entrypoint to generate or verify .github/workflows/ci.yaml."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Generate or verify CI workflow YAML; return 0 on success, 1 on drift/error, or 2 on usage."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  args = list(sys.argv[1:] if argv is None else argv)
  if args not in ([], ["--check"]):
    stderr.write("Usage: python -m tools.ci.generator [--check]\n")
    return 2
  check_only = args == ["--check"]
  try:
    error = check_or_write_workflow(check_only=check_only)
  except (OSError, ValueError) as err:
    stderr.write(f"{err}\n")
    return 1
  if error is not None:
    stderr.write(f"{error}\n")
    return 1
  action = "verified" if check_only else "generated"
  stdout.write(f"CI workflow {action}: {DEFAULT_WORKFLOW_PATH.relative_to(REPO_ROOT).as_posix()}\n")
  return 0


def check_or_write_workflow(
  check_only: bool,
  config_path: Path = DEFAULT_CONFIG_PATH,
  workflow_path: Path = DEFAULT_WORKFLOW_PATH,
  repo_root: Path = REPO_ROOT,
) -> str | None:
  """Verify or regenerate ci.yaml, returning an error string if check_only detects drift."""
  config = load_config(config_path, repo_root)
  expected = render_workflow(config).encode("utf-8")
  if check_only:
    if not workflow_path.is_file():
      return f"{workflow_path} does not exist; run `just fix` to generate it."
    actual = workflow_path.read_bytes()
    if actual != expected:
      return f"{workflow_path} is out of date with {config_path}; run `just fix` to regenerate it."
    return None

  workflow_path.write_bytes(expected)
  return None


def render_workflow(
  config: CiConfig,
  template_path: Path = DEFAULT_TEMPLATE_PATH,
) -> str:
  """Render .github/workflows/ci.yaml with static per-OS unrolled jobs and S0 binary handoff."""
  template = template_path.read_text(encoding="utf-8")
  jobs_by_id = {job.id: job for job in config.jobs}
  legs = expand_job_legs(config)
  env_block = "\n".join(dump_yaml({"env": dict[str, YamlValue](config.env)}, indent=0))
  dispatch_block = _build_workflow_dispatch_block(config)
  outputs_map: dict[str, YamlValue] = {
    leg.yaml_id: f"${{{{ steps.detect.outputs.{leg.yaml_id} }}}}" for leg in legs
  }
  outputs_block = "\n".join(dump_yaml({"outputs": outputs_map}, indent=4))
  jobs_block = "\n\n".join(
    "\n".join(dump_yaml({leg.yaml_id: _build_leg_dict(leg, jobs_by_id)}, indent=2)) for leg in legs
  )
  gate_needs_items: list[YamlItem] = [leg.yaml_id for leg in legs]
  gate_needs_block = "\n".join(dump_yaml(gate_needs_items, indent=6))

  checkout_ref = f"{_format_scalar(CHECKOUT_ACTION.value)} # {CHECKOUT_ACTION.comment}"
  rendered = (
    template.replace("__CI_NAME__", _format_scalar(config.name))
    .replace("  # __CI_WORKFLOW_DISPATCH__", dispatch_block)
    .replace("__CI_CHECKOUT_ACTION__", checkout_ref)
    .replace("# __CI_ENV__", env_block)
    .replace("    # __CI_OUTPUTS__", outputs_block)
    .replace("  # __CI_JOBS__", jobs_block)
    .replace("      # __CI_GATE_NEEDS__", gate_needs_block)
  )
  return HEADER + rendered


def dump_yaml(node: dict[str, YamlValue] | list[YamlItem], indent: int = 0) -> list[str]:
  """Serialize nested dicts, lists, flow maps, and block scalars into 2-space YAML lines."""
  if isinstance(node, dict):
    return _dump_mapping(node, indent)
  return _dump_sequence(node, indent)


def _build_workflow_dispatch_block(config: CiConfig) -> str:
  dispatch_ids = [job.id for job in config.jobs if job.dispatch_only]
  if not dispatch_ids:
    return "  workflow_dispatch:"
  options: list[YamlItem] = ["all", *dispatch_ids]
  spec: dict[str, YamlValue] = {
    "workflow_dispatch": {
      "inputs": {
        "scope": {
          "description": "Jobs to execute (all or a dispatch-only audit job)",
          "required": False,
          "default": "all",
          "type": "choice",
          "options": options,
        },
        "base_ref": {
          "description": "Optional base Git ref override (e.g. origin/main or HEAD~1)",
          "required": False,
          "default": "",
          "type": "string",
        },
      }
    }
  }
  return "\n".join(dump_yaml(spec, indent=2))


def _build_leg_dict(leg: ExpandedJobLeg, jobs_by_id: dict[str, JobSpec]) -> dict[str, YamlValue]:
  job = leg.job
  needs, if_expr = _build_needs_and_if(leg, jobs_by_id)
  spec: dict[str, YamlValue] = {
    "name": f"{job.emoji} {job.id} / {leg.runner.name}",
    "runs-on": leg.runner.os,
    "timeout-minutes": job.timeout_minutes,
    "needs": needs,
    "if": if_expr,
  }
  leg_env = _build_leg_env(leg)
  if leg_env:
    spec["env"] = leg_env

  checkout_with: dict[str, YamlValue] = {}
  if job.fetch_depth is not None:
    checkout_with["fetch-depth"] = job.fetch_depth
  checkout_with["persist-credentials"] = False

  steps: list[YamlItem] = [
    {"name": "🛒 Checkout repo", "uses": CHECKOUT_ACTION, "with": checkout_with},
    *_build_tool_dep_steps(leg),
    *(
      {
        "name": tc.name,
        "uses": CommentedScalar(tc.uses, tc.comment) if tc.comment is not None else tc.uses,
        **({"with": dict[str, YamlValue](tc.with_args)} if tc.with_args else {}),
      }
      for tc in job.toolchains
    ),
    {"name": job.step_name, "run": BlockScalar("\n".join(job.run))},
    *_build_upload_tool_steps(leg),
  ]
  spec["steps"] = steps
  return spec


def _build_needs_and_if(
  leg: ExpandedJobLeg,
  jobs_by_id: dict[str, JobSpec],
) -> tuple[YamlValue, YamlValue]:
  job = leg.job
  if not job.needs:
    return "determine-which-jobs", f"needs.determine-which-jobs.outputs.{leg.yaml_id} == 'true'"

  required_tools = set(job.tool_deps)
  ancestors = _ordered_transitive_ancestors(
    job, jobs_by_id, is_primary=leg.is_primary, required_tools=required_tools
  )
  needs_yaml: list[YamlItem] = ["determine-which-jobs"]
  conditions = [
    "always()",
    "!cancelled()",
    f"needs.determine-which-jobs.outputs.{leg.yaml_id} == 'true'",
  ]

  for anc, use_leg_swimlane in ancestors:
    anc_yaml_id = f"{anc.id}-{leg.runner.id}" if use_leg_swimlane else anc.id
    needs_yaml.append(anc_yaml_id)
    if anc.produces_tool is not None and anc.produces_tool in required_tools:
      conditions.append(f"needs.{anc_yaml_id}.result == 'success'")
    else:
      conditions.append(
        f"(needs.{anc_yaml_id}.result == 'success' || "
        f"needs.determine-which-jobs.outputs.{anc_yaml_id} != 'true')"
      )
  return needs_yaml, BlockScalar(" &&\n".join(conditions))


@dataclasses.dataclass(frozen=True)
class _AncestorTraversal:
  jobs_by_id: dict[str, JobSpec]
  swimlane_tools: set[str]
  order: list[str]
  swimlane_by_id: dict[str, bool]


def _ordered_transitive_ancestors(
  job: JobSpec,
  jobs_by_id: dict[str, JobSpec],
  *,
  is_primary: bool,
  required_tools: set[str],
) -> list[tuple[JobSpec, bool]]:
  state = _AncestorTraversal(
    jobs_by_id=jobs_by_id,
    swimlane_tools=set[str]() if is_primary else required_tools,
    order=[],
    swimlane_by_id={},
  )
  for direct_id in job.needs:
    _visit_transitive_ancestor(direct_id, state, use_leg_swimlane=not is_primary)
  return [(jobs_by_id[anc_id], state.swimlane_by_id[anc_id]) for anc_id in state.order]


def _visit_transitive_ancestor(
  dep_id: str,
  state: _AncestorTraversal,
  *,
  use_leg_swimlane: bool,
) -> None:
  dep_job = state.jobs_by_id[dep_id]
  produces_required = (
    dep_job.produces_tool is not None and dep_job.produces_tool in state.swimlane_tools
  )
  dep_uses_swimlane = dep_job.os_matrix and (use_leg_swimlane or produces_required)
  prev = state.swimlane_by_id.get(dep_id)
  if prev is not None:
    if prev or not dep_uses_swimlane:
      return
    state.swimlane_by_id[dep_id] = True
  else:
    state.swimlane_by_id[dep_id] = dep_uses_swimlane
  for parent_id in dep_job.needs:
    _visit_transitive_ancestor(parent_id, state, use_leg_swimlane=dep_uses_swimlane)
  if prev is None:
    state.order.append(dep_id)


def _build_leg_env(leg: ExpandedJobLeg) -> dict[str, YamlValue]:
  merged: dict[str, YamlValue] = dict[str, YamlValue](leg.job.env)
  if leg.job.dispatch_only:
    merged["CI_BASE_REF"] = "${{ github.event.inputs.base_ref }}"
  if "tarski" in leg.job.tool_deps:
    is_windows = leg.runner.os.startswith("windows")
    exe_name = "tarski.exe" if is_windows else "tarski"
    merged["TARSKI_BIN"] = f"tools/tarski/target/debug/{exe_name}"
  return merged


def _build_tool_dep_steps(leg: ExpandedJobLeg) -> list[YamlItem]:
  return [
    {
      "name": "🏛️ Set up prebuilt tarski",
      "uses": SETUP_TARSKI_ACTION,
      "with": {"artifact-name": f"tarski-{leg.runner.os}"},
    }
    for tool_id in leg.job.tool_deps
    if tool_id == "tarski"
  ]


def _build_upload_tool_steps(leg: ExpandedJobLeg) -> list[YamlItem]:
  if leg.job.produces_tool != "tarski":
    return []
  is_windows = leg.runner.os.startswith("windows")
  exe_name = "tarski.exe" if is_windows else "tarski"
  return [
    {
      "name": "⬆️ Upload prebuilt tarski binary",
      "uses": UPLOAD_ARTIFACT_ACTION,
      "with": {
        "name": f"tarski-{leg.runner.os}",
        "path": f"tools/tarski/target/debug/{exe_name}",
        "if-no-files-found": "error",
        "retention-days": 1,
      },
    }
  ]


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
  for key, val in mapping.items():
    prefix = f"{pad}{key}:"
    if isinstance(val, bool):
      lines.append(f"{prefix} {'true' if val else 'false'}")
    elif isinstance(val, int):
      lines.append(f"{prefix} {val}")
    elif isinstance(val, str):
      lines.append(f"{prefix} {_format_scalar(val)}")
    elif isinstance(val, CommentedScalar):
      lines.append(f"{prefix} {_format_scalar(val.value)} # {val.comment}")
    elif isinstance(val, BlockScalar):
      lines.append(f"{prefix} |")
      child_pad = " " * (indent + 2)
      lines.extend(f"{child_pad}{line}" for line in val.text.split("\n"))
    else:
      lines.append(prefix)
      lines.extend(dump_yaml(val, indent + 2))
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
