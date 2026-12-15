"""Unit tests for tools.py_repo_lint.digest Python AST signature, import, and constant scans."""

from tools.py_repo_lint import digest as py_digest


def test_extract_python_digest_and_constants() -> None:
  src = (
    "import sys\n"
    "MAX_ITEMS = 28\n"
    "MIN_DELTA = -3\n"
    "class Worker:\n"
    "  def step(self) -> int:\n"
    "    return 1\n"
    "def run(flag: bool) -> int:\n"
    "  return int(flag) + len(sys.argv)  # pyright: ignore[reportAny]\n"
  )
  digest = py_digest.extract_python_digest(src, include_signatures=True, allow_report_any=True)
  assert "def run(flag: bool) -> int" in digest.signatures
  assert "class Worker" in digest.signatures
  assert "def Worker.step(self) -> int" in digest.signatures
  assert "import sys" in digest.imports
  assert digest.boundary_decoder_suppressions == 1
  assert digest.unauthorized_suppressions == 0
  assert py_digest.extract_python_constants("tools/mod.py", src) == (
    ("MAX_ITEMS", "tools/mod.py: MAX_ITEMS = 28"),
    ("MIN_DELTA", "tools/mod.py: MIN_DELTA = -3"),
  )
  nul_digest = py_digest.extract_python_digest("x = 1\x00", include_signatures=True)
  assert nul_digest.signatures == frozenset()
  assert nul_digest.imports == frozenset()
  assert py_digest.extract_python_constants("tools/nul.py", "x = 1\x00") == ()
