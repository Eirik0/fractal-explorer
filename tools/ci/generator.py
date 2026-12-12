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
  JobSpec,
  MatrixOs,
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
FLOW_SCALAR_HAZARDS = frozenset(",[]{}")


@dataclasses.dataclass(frozen=True)
class BlockScalar:
  """A multiline YAML literal block scalar (`|`)."""

  text: str


@dataclasses.dataclass(frozen=True)
class CommentedScalar:
  """A YAML scalar followed by an inline trailing comment."""

  value: str
  comment: str


@dataclasses.dataclass(frozen=True)
class FlowMap:
  """A single-line inline YAML flow mapping (`{ k: v }`)."""

  items: dict[str, str]


CHECKOUT_ACTION = CommentedScalar(
  value="actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
  comment="v7.0.1",
)

type YamlItem = str | FlowMap | dict[str, YamlValue]
type YamlValue = (
  bool | int | str | BlockScalar | CommentedScalar | list[YamlItem] | dict[str, YamlValue]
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


def _format_scalar(value: str, *, in_flow: bool = False) -> str:
  is_flow_hazard = in_flow and any(ch in value for ch in FLOW_SCALAR_HAZARDS)
  if is_flow_hazard or _is_yaml_scalar_hazard(value):
    return json.dumps(value)
  return value


def _format_flow_map(flow: FlowMap) -> str:
  inner = ", ".join(f"{k}: {_format_scalar(v, in_flow=True)}" for k, v in flow.items.items())
  return f"{{ {inner} }}"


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


def _dump_sequence(items: list[YamlItem], indent: int) -> list[str]:
  pad = " " * indent
  lines: list[str] = []
  for item in items:
    if isinstance(item, str):
      lines.append(f"{pad}- {_format_scalar(item)}")
    elif isinstance(item, FlowMap):
      lines.append(f"{pad}- {_format_flow_map(item)}")
    else:
      rendered = _dump_mapping(item, indent + 2)
      lines.append(f"{pad}- {rendered[0].lstrip()}")
      lines.extend(rendered[1:])
  return lines


def dump_yaml(node: dict[str, YamlValue] | list[YamlItem], indent: int = 0) -> list[str]:
  """Serialize nested dicts, lists, flow maps, and block scalars into 2-space YAML lines."""
  if isinstance(node, dict):
    return _dump_mapping(node, indent)
  return _dump_sequence(node, indent)


def _build_needs_and_if(job: JobSpec) -> tuple[YamlValue, YamlValue]:
  if not job.needs:
    return "determine-which-jobs", f"needs.determine-which-jobs.outputs.{job.id} == 'true'"
  needs: list[YamlItem] = ["determine-which-jobs", *job.needs]
  conditions = [
    "always()",
    "!cancelled()",
    f"needs.determine-which-jobs.outputs.{job.id} == 'true'",
    *(
      f"(needs.{dep}.result == 'success' || needs.determine-which-jobs.outputs.{dep} != 'true')"
      for dep in job.needs
    ),
  ]
  return needs, BlockScalar(" &&\n".join(conditions))


def _build_job_dict(job: JobSpec, matrix_os: tuple[MatrixOs, ...]) -> dict[str, YamlValue]:
  runner_label = "${{ matrix.name }}" if job.os_matrix else "🐧 ubuntu"
  runs_on = "${{ matrix.os }}" if job.os_matrix else "ubuntu-latest"
  needs, if_expr = _build_needs_and_if(job)

  spec: dict[str, YamlValue] = {
    "name": f"{job.emoji} {job.id} / {runner_label}",
    "runs-on": runs_on,
    "timeout-minutes": job.timeout_minutes,
    "needs": needs,
    "if": if_expr,
  }
  if job.env:
    spec["env"] = dict[str, YamlValue](job.env)
  if job.os_matrix:
    include_items: list[YamlItem] = [
      FlowMap({"name": entry.name, "os": entry.os}) for entry in matrix_os
    ]
    spec["strategy"] = {"matrix": {"include": include_items}}

  checkout_with: dict[str, YamlValue] = {}
  if job.fetch_depth is not None:
    checkout_with["fetch-depth"] = job.fetch_depth
  checkout_with["persist-credentials"] = False

  steps: list[YamlItem] = [
    {
      "name": "🛒 Checkout repo",
      "uses": CHECKOUT_ACTION,
      "with": checkout_with,
    },
    *(
      {
        "name": tc.name,
        "uses": CommentedScalar(tc.uses, tc.comment) if tc.comment is not None else tc.uses,
        **({"with": dict[str, YamlValue](tc.with_args)} if tc.with_args else {}),
      }
      for tc in job.toolchains
    ),
    {"name": job.step_name, "run": BlockScalar("\n".join(job.run))},
  ]
  spec["steps"] = steps
  return spec


def render_workflow(
  config: CiConfig,
  template_path: Path = DEFAULT_TEMPLATE_PATH,
) -> str:
  """Render .github/workflows/ci.yaml by filling template.yaml with serialized job dicts."""
  template = template_path.read_text(encoding="utf-8")
  env_block = "\n".join(dump_yaml({"env": dict[str, YamlValue](config.env)}, indent=0))
  outputs_map: dict[str, YamlValue] = {
    job.id: f"${{{{ steps.detect.outputs.{job.id} }}}}" for job in config.jobs
  }
  outputs_block = "\n".join(dump_yaml({"outputs": outputs_map}, indent=4))
  jobs_block = "\n\n".join(
    "\n".join(dump_yaml({job.id: _build_job_dict(job, config.matrix_os)}, indent=2))
    for job in config.jobs
  )
  gate_needs_items: list[YamlItem] = [job.id for job in config.jobs]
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


def main() -> None:
  """CLI entrypoint to generate or verify .github/workflows/ci.yaml."""
  sys.exit(run_cli())


if __name__ == "__main__":
  main()
