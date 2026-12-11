"""Unit tests for tools.ci.agents_md."""

import io
from pathlib import Path

from tools.ci import agents_md


def test_agents_md_checks_lf_byte_budget_and_cli_exit_codes(tmp_path: Path) -> None:
  path = tmp_path / "AGENTS.md"
  assert agents_md.check_agents_md(path) is not None

  err = io.StringIO()
  assert agents_md.run_cli(["--unknown"], err_stream=err) == 2
  assert "Usage:" in err.getvalue()

  missing_err = io.StringIO()
  assert agents_md.run_cli(["--path", str(path)], err_stream=missing_err) == 1
  assert "does not exist" in missing_err.getvalue()

  path.write_bytes(b"# AGENTS.md\nclean\n")
  assert agents_md.check_agents_md(path) is None
  ok_out = io.StringIO()
  assert agents_md.run_cli(["--path", str(path)], out_stream=ok_out) == 0
  assert "AGENTS.md ok" in ok_out.getvalue()

  path.write_bytes(b"# AGENTS.md\r\ncrlf\r\n")
  assert "CRLF" in (agents_md.check_agents_md(path) or "")

  path.write_bytes(b"a" * agents_md.AGENTS_MD_BYTE_BUDGET)
  assert "15000" in (agents_md.check_agents_md(path) or "")
