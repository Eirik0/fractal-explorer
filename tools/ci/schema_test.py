"""Unit tests for tools.ci.schema lane-leg IR expansion and dependency gate resolution."""

import pytest

from tools.ci import generator, schema


def test_expand_lane_legs_resolves_primary_fallback_and_tool_gates() -> None:
  ubuntu = schema.MatrixOs(id="ubuntu", name="ubuntu", os="ubuntu-latest")
  windows = schema.MatrixOs(id="windows", name="windows", os="windows-latest")
  macos = schema.MatrixOs(id="macos", name="macos", os="macos-latest")
  jobs = (
    schema.JobSpec(
      id="check-s0",
      emoji="🏛️",
      toolchains=(),
      paths=("a",),
      step_name="S0",
      run=("echo s0",),
      produces_tool="tarski",
    ),
    schema.JobSpec(
      id="check-lint",
      emoji="🐍",
      toolchains=(),
      paths=("a",),
      step_name="Lint",
      run=("echo lint",),
    ),
    schema.JobSpec(
      id="check-tests",
      emoji="🧪",
      toolchains=(),
      paths=("a",),
      step_name="Tests",
      run=("echo tests",),
      tool_deps=("tarski",),
    ),
  )
  lanes = (
    schema.LaneSpec(id="s0-tarski", emoji="🏛️", runners=("ubuntu", "windows"), checks=("check-s0",)),
    schema.LaneSpec(id="python", emoji="🐍", runners=("ubuntu",), checks=("check-lint",)),
    schema.LaneSpec(
      id="pytest",
      emoji="🧫",
      runners=("ubuntu", "windows"),
      needs=("python",),
      checks=("check-tests",),
    ),
  )
  ci_config = schema.CiConfig(
    name="CI",
    env={},
    always_trigger_paths=(),
    matrix_os=(ubuntu, windows, macos),
    targets={},
    jobs=jobs,
    lanes=lanes,
  )

  legs_by_id = {leg.yaml_id: leg for leg in schema.expand_lane_legs(ci_config)}
  assert set(legs_by_id) == {
    "s0-tarski",
    "s0-tarski-windows",
    "python",
    "pytest",
    "pytest-windows",
  }
  assert legs_by_id["python"].dep_gates == ()
  assert legs_by_id["pytest"].dep_gates == (
    schema.LaneDepGate(dep_yaml_id="python", gate_output="lane-python"),
    schema.LaneDepGate(dep_yaml_id="s0-tarski", gate_output="check-s0"),
  )
  assert legs_by_id["pytest-windows"].dep_gates == (
    schema.LaneDepGate(dep_yaml_id="python", gate_output="lane-python"),
    schema.LaneDepGate(dep_yaml_id="s0-tarski-windows", gate_output="check-s0"),
  )

  bad_cross = schema.CiConfig(
    name="CI",
    env={},
    always_trigger_paths=(),
    matrix_os=(ubuntu, windows, macos),
    targets={},
    jobs=jobs,
    lanes=(
      schema.LaneSpec(id="mac-only", emoji="🍏", runners=("macos",), checks=("check-lint",)),
      schema.LaneSpec(
        id="win-only",
        emoji="🖼️",
        runners=("windows",),
        needs=("mac-only",),
        checks=("check-s0",),
      ),
    ),
  )
  with pytest.raises(ValueError, match="cannot depend on lane 'mac-only'"):
    schema.expand_lane_legs(bad_cross)


def test_expand_lane_legs_merges_runners_for_shared_lane_ids_on_disjoint_runners() -> None:
  ubuntu = schema.MatrixOs(id="ubuntu", name="ubuntu", os="ubuntu-latest")
  windows = schema.MatrixOs(id="windows", name="windows", os="windows-latest")
  macos = schema.MatrixOs(id="macos", name="macos", os="macos-latest")
  jobs = (
    schema.JobSpec(
      id="check-lint",
      emoji="📎",
      toolchains=(),
      paths=("a",),
      step_name="Lint",
      run=("echo lint",),
    ),
    schema.JobSpec(
      id="check-tests",
      emoji="🦀",
      toolchains=(),
      paths=("a",),
      step_name="Tests",
      run=("echo tests",),
    ),
  )
  ci_config = schema.CiConfig(
    name="CI",
    env={},
    always_trigger_paths=(),
    matrix_os=(ubuntu, windows, macos),
    targets={},
    jobs=jobs,
    lanes=(
      schema.LaneSpec(id="rust", emoji="🦀", runners=("ubuntu",), checks=("check-lint",)),
      schema.LaneSpec(id="rust", emoji="🦀", runners=("windows",), checks=("check-tests",)),
      schema.LaneSpec(
        id="downstream",
        emoji="🔬",
        runners=("windows", "macos"),
        needs=("rust",),
        checks=("check-lint",),
      ),
    ),
  )

  legs_by_id = {leg.yaml_id: leg for leg in schema.expand_lane_legs(ci_config)}
  assert set(legs_by_id) == {"rust", "rust-windows", "downstream-windows", "downstream-macos"}
  assert legs_by_id["downstream-windows"].dep_gates == (
    schema.LaneDepGate(dep_yaml_id="rust-windows", gate_output="lane-rust-windows"),
  )
  assert legs_by_id["downstream-macos"].dep_gates == (
    schema.LaneDepGate(dep_yaml_id="rust", gate_output="lane-rust"),
  )


def test_expand_lane_legs_transitively_closes_three_hop_lane_needs() -> None:
  ubuntu = schema.MatrixOs(id="ubuntu", name="ubuntu", os="ubuntu-latest")
  jobs = tuple(
    schema.JobSpec(
      id=f"check-{suffix}",
      emoji="🧪",
      toolchains=(),
      paths=("a",),
      step_name=f"Check {suffix}",
      run=(f"echo {suffix}",),
    )
    for suffix in ("a", "b", "c")
  )
  ci_config = schema.CiConfig(
    name="CI",
    env={},
    always_trigger_paths=(),
    matrix_os=(ubuntu,),
    targets={},
    jobs=jobs,
    lanes=(
      schema.LaneSpec(id="lane-a", emoji="🅰️", runners=("ubuntu",), checks=("check-a",)),
      schema.LaneSpec(
        id="lane-b", emoji="🅱️", runners=("ubuntu",), needs=("lane-a",), checks=("check-b",)
      ),
      schema.LaneSpec(
        id="lane-c", emoji="🇨", runners=("ubuntu",), needs=("lane-b",), checks=("check-c",)
      ),
    ),
  )

  legs_by_id = {leg.yaml_id: leg for leg in schema.expand_lane_legs(ci_config)}
  assert legs_by_id["lane-c"].dep_gates == (
    schema.LaneDepGate(dep_yaml_id="lane-b", gate_output="lane-lane-b"),
    schema.LaneDepGate(dep_yaml_id="lane-a", gate_output="lane-lane-a"),
  )
  rendered = generator.render_workflow(ci_config)
  lane_c_block = rendered.split("\n  lane-c:\n", 1)[1].split("\n\n  ", 1)[0]
  assert "      - lane-b\n" in lane_c_block
  assert "      - lane-a\n" in lane_c_block
  assert (
    "(needs.lane-a.result == 'success' || needs.determine-which-jobs.outputs.lane-lane-a != 'true')"
    in lane_c_block
  )
  assert (
    "(needs.lane-b.result == 'success' || needs.determine-which-jobs.outputs.lane-lane-b != 'true')"
    in lane_c_block
  )
