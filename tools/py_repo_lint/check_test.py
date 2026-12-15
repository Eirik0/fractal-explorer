"""Unit tests for tools.py_repo_lint.check Python AST outline, suppression, and layout checks."""

import io
from pathlib import Path

import pytest
from hypothesis import given, settings, strategies as st

from tools.py_repo_lint import check as py_repo_lint


def test_accepts_public_first_stepdown_tdz_defaults_and_mutual_recursion() -> None:
  valid_source = (
    '"""Clean module docstring."""\n'
    "import dataclasses\n"
    "import pathlib\n"
    "from typing import Protocol\n\n"
    "class _Clock(Protocol):\n"
    "  def now(self) -> float: ...\n\n"
    "@dataclasses.dataclass(frozen=True)\n"
    "class _Config:\n"
    "  limit: int\n\n"
    "def _default_hook() -> str:\n"
    '  return "ok"\n\n'
    "class Service:\n"
    "  def __init__(self, hook: str = _default_hook()) -> None:\n"
    "    self._hook = hook\n\n"
    "  def run(self) -> str:\n"
    "    return self._step_a()\n\n"
    "  def _step_a(self) -> str:\n"
    "    return self._step_b()\n\n"
    "  def _step_b(self) -> str:\n"
    "    return self._hook\n\n"
    "def execute(root: pathlib.Path, clock: _Clock | None = None) -> str:\n"
    "  _ = (root, clock, _Config(1))\n"
    "  return _even(4)\n\n"
    "def _even(n: int) -> str:\n"
    '  return "done" if n == 0 else _odd(n - 1)\n\n'
    "def _odd(n: int) -> str:\n"
    "  return _even(n - 1)\n\n"
    'if __name__ == "__main__":\n'
    '  execute(pathlib.Path("."))\n'
  )
  assert py_repo_lint.analyze_python_file("tools/sample.py", valid_source) == ()
  test_source = "class _Fake:\n  pass\n\ndef test_uses_fake() -> None:\n  _ = _Fake()\n"
  assert py_repo_lint.analyze_python_file("tools/sample_test.py", test_source) == ()
  for rel in (
    "tools/py_repo_lint/__main__.py",
    "tools/py_repo_lint/check.py",
    "tools/py_repo_lint/check_test.py",
    "tools/py_repo_lint/digest.py",
    "tools/py_repo_lint/digest_test.py",
    "tools/py_repo_lint/hygiene.py",
    "tools/py_repo_lint/hygiene_test.py",
    "tools/py_repo_lint/outline.py",
    "tools/py_repo_lint/outline_test.py",
  ):
    src = (py_repo_lint.REPO_ROOT / rel).read_text(encoding="utf-8")
    assert py_repo_lint.analyze_python_file(rel, src) == ()


def test_flags_import_band_tail_main_public_first_stepdown_and_suppressions() -> None:
  bad_source = (
    "# ======== Banner ========\n"
    "# TODO: remove this\n"
    "def _call_time_helper() -> int:\n"
    "  return 1\n\n"
    'if __name__ == "__main__":\n'
    "  _call_time_helper()\n\n"
    "import os\n\n"
    "def second_public() -> int:\n"
    "  return _call_time_helper()  # noqa: S603\n\n"
    "def first_public() -> int:\n"
    "  return second_public() + len(os.name)\n"
  )
  diags = py_repo_lint.analyze_python_file("tools/bad.py", bad_source)
  rules = [diag.rule for diag in diags]
  assert "py-comment-hygiene" in rules
  assert "py-no-suppression" in rules
  assert "py-tail-main" in rules
  assert "py-import-band" in rules
  assert "py-public-first" in rules
  assert "py-call-stepdown" in rules


def test_allows_report_any_only_on_configured_decoder_paths_and_detects_stale_baseline(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  (tmp_path / "repo_lint.toml").write_text(
    '[general]\nbaseline_path = "repo_lint_waivers.toml"\n\n'
    '[framework_topology]\nallowed_suppression_paths = ["tools/ci/decoders.py"]\n',
    encoding="utf-8",
  )
  (tmp_path / "tools" / "ci").mkdir(parents=True)
  (tmp_path / "tools" / "ci" / "decoders.py").write_text(
    "import json\n\n"
    "def decode(raw: str) -> object:\n"
    "  return json.loads(raw)  # pyright: ignore[reportAny]\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "ci" / "decoders_test.py").write_text(
    "def test_decode() -> None:\n  assert True\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "legacy.py").write_text(
    "def _helper() -> int:\n  return 1\n\ndef public_api() -> int:\n  return _helper()\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "legacy_test.py").write_text(
    "def test_public_api() -> None:\n  assert True\n",
    encoding="utf-8",
  )
  (tmp_path / "repo_lint_waivers.toml").write_text(
    "[entries]\n"
    '"tools/ci/decoders.py" = ["py-public-first", "prop-case-bound"]\n'
    '"tools/legacy.py" = ["py-public-first"]\n'
    '"tools/other.ts" = ["non-python-rule", "prop-case-bound"]\n',
    encoding="utf-8",
  )

  diags = py_repo_lint.check_repository(tmp_path)
  assert [(d.file, d.rule) for d in diags] == [
    ("tools/ci/decoders.py", "py-stale-baseline"),
    ("tools/ci/decoders.py", "py-stale-baseline"),
  ]

  (tmp_path / "repo_lint_waivers.toml").write_text(
    '[entries]\n"tools/legacy.py" = ["py-public-first"]\n',
    encoding="utf-8",
  )
  out = io.StringIO()
  err = io.StringIO()
  assert (
    py_repo_lint.run_cli(["check", "--format=agent-jsonl"], repo_root=tmp_path, out_stream=out) == 0
  )
  assert out.getvalue() == ""

  monkeypatch.setenv("NO_COLOR", "1")
  (tmp_path / "repo_lint_waivers.toml").write_text("[entries]\n", encoding="utf-8")
  assert py_repo_lint.run_cli(["check"], repo_root=tmp_path, err_stream=err) == 1
  assert "\x1b[" not in err.getvalue()
  assert "py-public-first" in err.getvalue()
  assert py_repo_lint.run_cli(["--unknown"], repo_root=tmp_path, err_stream=io.StringIO()) == 2


def test_detects_file_wide_ruff_noqa_spaceless_ignores_pyright_modes_and_stratum_isolation(
  tmp_path: Path,
) -> None:
  for pragma in (
    "# ruff: noqa: S603\nx = 1\n",
    "## noqa: S603\nx = 1\n",
    "# flake8: noqa\nx = 1\n",
    "x = 1  # type:ignore[assignment]\n",
    "x = 1  ## type: ignore\n",
    "x = 1  # pyright:ignore[reportAny]\n",
    "x = 1  ## pyright: ignore[reportUnknownVariableType]\n",
    "x = 1  # pyright: ignore[reportAny]  # pyright:ignore\n",
    "# pyright: reportAny=false\nx = 1\n",
    "# pyright: strictParameterNoneValue=false, reportAny=false\nx = 1\n",
    "# pyright: basic\nx = 1\n",
  ):
    diags = py_repo_lint.analyze_python_file("tools/ci/decoders.py", pragma, allow_report_any=True)
    assert any(d.rule == "py-no-suppression" for d in diags), f"missed pragma: {pragma}"

  (tmp_path / "repo_lint.toml").write_text(
    '[general]\nbaseline_path = "repo_lint_waivers.toml"\n'
    'project_manifest_path = "project.toml"\n\n'
    '[framework_topology]\nshell_entrypoints = ["tools/launcher/dev.py"]\n',
    encoding="utf-8",
  )
  (tmp_path / "project.toml").write_text(
    '[[targets]]\nid = "tools"\nstratum = "s0"\npaths = ["tools/**"]\n\n'
    '[[targets]]\nid = "gov"\nstratum = "s2"\npaths = [".agents/**"]\n',
    encoding="utf-8",
  )
  (tmp_path / "tools" / "ci").mkdir(parents=True)
  (tmp_path / "tools" / "launcher").mkdir(parents=True)
  (tmp_path / ".agents" / "skills" / "demo" / "scripts").mkdir(parents=True)
  (tmp_path / ".agents" / "skills" / "demo" / "scripts" / "demo_skill.py").write_text(
    "VALUE = 1\n", encoding="utf-8"
  )
  (tmp_path / "tools" / "ci" / "types_only.py").write_text(
    "from typing import Protocol\n\nclass Runner(Protocol):\n  def run(self) -> int: ...\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "launcher" / "dev.py").write_text(
    "def main() -> int:\n  return 0\n", encoding="utf-8"
  )
  (tmp_path / "tools" / "ci" / "untested.py").write_text(
    "import demo_skill\n\ndef execute() -> int:\n  return demo_skill.VALUE\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "ci" / "covered.py").write_text(
    "def compute() -> int:\n  return 42\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "ci" / "covered_test").mkdir(parents=True)
  (tmp_path / "tools" / "ci" / "covered_test" / "cases_test.py").write_text(
    (
      "def test_cases() -> None:\n"
      "  def fake_inner() -> int:\n"
      "    return 42\n"
      "  assert fake_inner() == 42\n"
    ),
    encoding="utf-8",
  )
  (tmp_path / "tools" / "ci" / "helper_only.py").write_text(
    "def compute() -> int:\n  return 7\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "ci" / "helper_only_test").mkdir(parents=True)
  (tmp_path / "tools" / "ci" / "helper_only_test" / "fixtures.py").write_text(
    "VALUE = 7\n",
    encoding="utf-8",
  )

  repo_diags = py_repo_lint.check_repository(tmp_path)
  assert [(d.file, d.rule) for d in repo_diags] == [
    ("tools/ci/helper_only.py", "py-colocated-test"),
    ("tools/ci/untested.py", "py-colocated-test"),
    ("tools/ci/untested.py", "py-stratum-isolation"),
  ]


@settings(max_examples=50)
@given(source=st.text(max_size=200))
def test_analyze_python_file_is_total_on_arbitrary_utf8_source(source: str) -> None:
  diags = py_repo_lint.analyze_python_file("tools/fuzz_sample.py", source)
  for diag in diags:
    assert diag.file == "tools/fuzz_sample.py"
    assert diag.line >= 1
    assert diag.severity == "error"
