"""Unit tests for tools.py_repo_lint.check Python AST outline, suppression, and layout checks."""
# cSpell:words pyvenv

import io
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import cast

import pytest
from hypothesis import given, settings, strategies as st

from tools.ci.decoders import load_json_object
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


def test_single_file_cli_and_stdin_mode_suppress_waivers_without_stale_baseline_noise(
  tmp_path: Path,
) -> None:
  (tmp_path / "repo_lint.toml").write_text(
    "[general]\n"
    "agents_md_hard_max_bytes = 22000\n"
    'agents_md_path = "AGENTS.md"\n'
    "agents_md_soft_max_bytes = 15000\n"
    'baseline_path = "repo_lint_waivers.toml"\n'
    "max_directory_stems = 12\n"
    "max_doc_fence_columns = 100\n"
    'project_manifest_path = "project.toml"\n',
    encoding="utf-8",
  )
  (tmp_path / "project.toml").write_text(
    '[[targets]]\nid = "tools"\nstratum = "s0"\npaths = ["tools/**"]\n\n'
    '[[targets]]\nid = "gov"\nstratum = "s2"\npaths = [".agents/**"]\n',
    encoding="utf-8",
  )
  (tmp_path / "repo_lint_waivers.toml").write_text(
    '[entries]\n"tools/other.py" = ["py-public-first"]\n"tools/target.py" = ["py-public-first"]\n',
    encoding="utf-8",
  )
  (tmp_path / "tools").mkdir(parents=True)
  (tmp_path / ".agents" / "skills" / "demo" / "scripts").mkdir(parents=True)
  (tmp_path / ".agents" / "skills" / "demo" / "scripts" / "demo_mod.py").write_text(
    "X = 1\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "other.py").write_text(
    "def clean() -> int:\n  return 1\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "other_test.py").write_text(
    "def test_clean() -> None:\n  assert True\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "target.py").write_text(
    "def _first() -> int:\n  return 1\n\ndef public_fn() -> int:\n  return _first()\n",
    encoding="utf-8",
  )
  (tmp_path / "tools" / "target_test.py").write_text(
    "def test_target() -> None:\n  assert True\n",
    encoding="utf-8",
  )

  out_clean = io.StringIO()
  rc_clean = py_repo_lint.run_cli(
    ["check", "--root", str(tmp_path), "--file", "tools/target.py", "--format=agent-jsonl"],
    out_stream=out_clean,
  )
  assert rc_clean == 0
  assert out_clean.getvalue() == ""

  dirty_stdin = io.StringIO(
    "import demo_mod\n\n# TODO: temporary\ndef public_fn() -> int:\n  return demo_mod.X\n"
  )
  out_dirty = io.StringIO()
  rc_dirty = py_repo_lint.run_cli(
    [
      "check",
      f"--root={tmp_path}",
      "--file=tools/target.py",
      "--stdin",
      "--format=agent-jsonl",
    ],
    in_stream=dirty_stdin,
    out_stream=out_dirty,
  )
  assert rc_dirty == 1
  lines = out_dirty.getvalue().strip().splitlines()
  assert len(lines) == 2
  assert '"py-stratum-isolation"' in lines[0]
  assert '"py-comment-hygiene"' in lines[1]

  assert (
    py_repo_lint.run_cli(["check", "--stdin"], repo_root=tmp_path, err_stream=io.StringIO()) == 2
  )
  assert py_repo_lint.check_single_file(tmp_path, "README.md") == ()


def _newest_repo_lint_source_mtime(tool_dir: Path) -> float:
  newest = 0.0
  for manifest_name in ("Cargo.toml", "Cargo.lock"):
    manifest = tool_dir / manifest_name
    if manifest.is_file():
      newest = max(newest, manifest.stat().st_mtime)
  crates_dir = tool_dir / "crates"
  for path in crates_dir.rglob("*"):
    if not path.is_file():
      continue
    is_manifest = path.name == "Cargo.toml"
    is_prod_rs = (
      path.suffix == ".rs"
      and not path.name.endswith("_test.rs")
      and not any(part.endswith("_test") or part == "tests" for part in path.parts)
    )
    if is_manifest or is_prod_rs:
      newest = max(newest, path.stat().st_mtime)
  return newest


def _resolve_prebuilt_or_local_repo_lint_bin() -> Path:
  repo_root = py_repo_lint.REPO_ROOT
  env_bin = os.environ.get("REPO_LINT_BIN", "").strip()
  if env_bin:
    candidate = Path(env_bin)
    resolved = candidate if candidate.is_absolute() else (repo_root / candidate)
    if resolved.is_file():
      return resolved
    if os.name == "nt" and resolved.with_suffix(".exe").is_file():
      return resolved.with_suffix(".exe")
    msg = f"REPO_LINT_BIN override points to missing binary: {resolved}"
    raise FileNotFoundError(msg)

  tool_dir = repo_root / "tools" / "repo_lint"
  cargo_target_env = os.environ.get("CARGO_TARGET_DIR", "").strip()
  if cargo_target_env:
    target_candidate = Path(cargo_target_env)
    target_dir = (
      target_candidate if target_candidate.is_absolute() else (repo_root / target_candidate)
    )
  else:
    target_dir = tool_dir / "target"
  exe_name = "repo_lint.exe" if os.name == "nt" else "repo_lint"
  debug_bin = target_dir / "debug" / exe_name
  if debug_bin.is_file() and debug_bin.stat().st_mtime >= _newest_repo_lint_source_mtime(tool_dir):
    return debug_bin

  subprocess.run(
    [
      "cargo",
      "build",
      "--quiet",
      "--locked",
      "--manifest-path",
      str(tool_dir / "Cargo.toml"),
      "--bin",
      "repo_lint",
    ],
    cwd=repo_root,
    check=True,
    timeout=120,
  )
  return debug_bin


def _stage_hermetic_venv_and_py_linter(workspace: Path) -> None:
  repo_root = py_repo_lint.REPO_ROOT
  src_pkg = repo_root / "tools" / "py_repo_lint"
  dst_pkg = workspace / "tools" / "py_repo_lint"
  dst_pkg.mkdir(parents=True, exist_ok=True)
  src_ci = repo_root / "tools" / "ci"
  dst_ci = workspace / "tools" / "ci"
  dst_ci.mkdir(parents=True, exist_ok=True)
  (workspace / "tools" / "__init__.py").write_text("", encoding="utf-8")
  for mod_name in ("__init__.py", "__main__.py", "check.py", "hygiene.py", "outline.py"):
    shutil.copy2(src_pkg / mod_name, dst_pkg / mod_name)
  for ci_mod in ("__init__.py", "config.py", "decoders.py"):
    shutil.copy2(src_ci / ci_mod, dst_ci / ci_mod)

  if os.name == "nt":
    scripts_dir = workspace / ".venv" / "Scripts"
    scripts_dir.mkdir(parents=True, exist_ok=True)
    shutil.copy2(Path(sys.executable), scripts_dir / "python.exe")
    base_exe = Path(getattr(sys, "_base_executable", sys.executable)).resolve()
    (workspace / ".venv" / "pyvenv.cfg").write_text(
      f"home = {base_exe.parent}\ninclude-system-site-packages = false\n",
      encoding="utf-8",
    )
  else:
    bin_dir = workspace / ".venv" / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)
    (bin_dir / "python").symlink_to(Path(sys.executable).resolve())


def _encode_lsp_frame(payload: dict[str, object]) -> bytes:
  body = json.dumps(payload).encode("utf-8")
  header = f"Content-Length: {len(body)}\r\n\r\n".encode("ascii")
  return header + body


def _decode_lsp_frames(raw: bytes) -> list[dict[str, object]]:
  messages: list[dict[str, object]] = []
  cursor = 0
  while cursor < len(raw):
    sep = raw.find(b"\r\n\r\n", cursor)
    if sep < 0:
      break
    header = raw[cursor:sep].decode("ascii")
    length = next(
      int(line.split(":", 1)[1].strip())
      for line in header.split("\r\n")
      if line.lower().startswith("content-length:")
    )
    body_start = sep + 4
    body_end = body_start + length
    messages.append(load_json_object(raw[body_start:body_end].decode("utf-8")))
    cursor = body_end
  return messages


def test_repo_lint_lsp_runs_hermetic_python_subprocess_bridge(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  with monkeypatch.context() as ctx:
    ctx.setenv("REPO_LINT_BIN", str(tmp_path / "missing_repo_lint_override"))
    with pytest.raises(FileNotFoundError, match="REPO_LINT_BIN"):
      _resolve_prebuilt_or_local_repo_lint_bin()

  repo_lint_bin = _resolve_prebuilt_or_local_repo_lint_bin()
  _stage_hermetic_venv_and_py_linter(tmp_path)
  (tmp_path / "repo_lint.toml").write_text(
    "[general]\n"
    "agents_md_hard_max_bytes = 22000\n"
    'agents_md_path = "AGENTS.md"\n'
    "agents_md_soft_max_bytes = 15000\n"
    'baseline_path = "repo_lint_waivers.toml"\n'
    "max_directory_stems = 12\n"
    "max_doc_fence_columns = 100\n"
    'project_manifest_path = "project.toml"\n',
    encoding="utf-8",
  )
  (tmp_path / "project.toml").write_text(
    '[[targets]]\nid = "tools"\nstratum = "s0"\npaths = ["tools/**"]\n',
    encoding="utf-8",
  )
  sample_py = tmp_path / "tools" / "sample.py"
  sample_py.write_text("def ok() -> int:\n  return 1\n", encoding="utf-8")
  (tmp_path / "tools" / "sample_test.py").write_text(
    "def test_ok() -> None:\n  assert True\n",
    encoding="utf-8",
  )

  wire_input = b"".join(
    [
      _encode_lsp_frame(
        {
          "jsonrpc": "2.0",
          "id": 1,
          "method": "initialize",
          "params": {"rootUri": tmp_path.as_uri()},
        }
      ),
      _encode_lsp_frame(
        {
          "jsonrpc": "2.0",
          "method": "textDocument/didOpen",
          "params": {
            "textDocument": {
              "uri": sample_py.as_uri(),
              "version": 1,
              "text": "# TODO: bridge check\ndef ok() -> int:\n  return 1\n",
            }
          },
        }
      ),
      _encode_lsp_frame({"jsonrpc": "2.0", "id": 2, "method": "shutdown"}),
      _encode_lsp_frame({"jsonrpc": "2.0", "method": "exit"}),
    ]
  )
  completed = subprocess.run(
    [str(repo_lint_bin), "lsp", "--root", str(tmp_path)],
    input=wire_input,
    capture_output=True,
    check=False,
    timeout=30,
  )
  assert completed.returncode == 0, completed.stderr.decode("utf-8", errors="replace")
  frames = _decode_lsp_frames(completed.stdout)
  publish = next(f for f in frames if f.get("method") == "textDocument/publishDiagnostics")
  params = cast("dict[str, object]", publish["params"])
  diags = cast("list[dict[str, object]]", params["diagnostics"])
  codes = {str(d.get("code")) for d in diags}
  assert "comment-hygiene" in codes


@settings(max_examples=50)
@given(source=st.text(max_size=200))
def test_analyze_python_file_is_total_on_arbitrary_utf8_source(source: str) -> None:
  diags = py_repo_lint.analyze_python_file("tools/fuzz_sample.py", source)
  for diag in diags:
    assert diag.file == "tools/fuzz_sample.py"
    assert diag.line >= 1
    assert diag.severity == "error"
