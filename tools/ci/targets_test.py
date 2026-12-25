"""Unit and property tests for `tools.ci.targets` Target-DAG and canonical glob validation."""

from pathlib import Path

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci import targets


def _seed_target_repo(root: Path) -> None:
  (root / "src").mkdir(parents=True, exist_ok=True)
  (root / "package.json").write_text("{}\n", encoding="utf-8")


def test_load_project_targets_rejects_cycles_and_stratum_violations(tmp_path: Path) -> None:
  _seed_target_repo(tmp_path)
  valid_project = """
[[targets]]
id = "tarski"
stratum = "s0"
paths = ["package.json"]

[[targets]]
id = "app"
stratum = "s1"
paths = ["src/**"]
"""
  loaded = targets.load_project_targets(tmp_path, valid_project)
  assert set(loaded) == {"tarski", "app"}

  cycle_project = """
[[targets]]
id = "a"
stratum = "s0"
paths = ["package.json"]
deps = ["b"]

[[targets]]
id = "b"
stratum = "s0"
paths = ["src/**"]
deps = ["a"]
"""
  with pytest.raises(ValueError, match=r"Cycle detected in project\.toml Target-DAG"):
    targets.load_project_targets(tmp_path, cycle_project)

  bad_stratum_edge = """
[[targets]]
id = "tool"
stratum = "s0"
paths = ["package.json"]

[[targets]]
id = "runtime"
stratum = "s1"
paths = ["src/**"]
deps = ["tool"]
"""
  with pytest.raises(ValueError, match="Stratum 's1' target 'runtime' cannot depend on"):
    targets.load_project_targets(tmp_path, bad_stratum_edge)

  artifact_cycle_project = """
[[targets]]
id = "a"
stratum = "s1"
paths = ["package.json"]
artifact_deps = ["b"]

[[targets]]
id = "b"
stratum = "s1"
paths = ["src/**"]
deps = ["a"]
"""
  with pytest.raises(ValueError, match=r"Cycle detected in project\.toml Target-DAG"):
    targets.load_project_targets(tmp_path, artifact_cycle_project)


@settings(max_examples=40)
@given(
  bad_pattern=st.one_of(
    st.just(""),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"./{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"/{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc/_-").map(lambda s: f"{s}/"),
    st.text(min_size=1, max_size=12, alphabet="abc_-").map(lambda s: f"src\\{s}"),
    st.text(min_size=1, max_size=12, alphabet="abc_-").map(lambda s: f"src/*.{{{s},ts}}"),
  )
)
def test_validate_glob_syntax_rejects_non_canonical_or_brace_globs(bad_pattern: str) -> None:
  with pytest.raises(ValueError, match=r"(Non-canonical CI path|Unsupported glob syntax)"):
    targets.validate_glob_syntax(bad_pattern)
