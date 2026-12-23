"""Tests for Python AST/tokenize and multi-language diff scanners in review_loop.digest_scanners."""

from pathlib import Path

from review_loop.digest import build_structural_digest
from review_loop.digest_scanners import collect_workflow_triggers
from review_loop.git_diff import collect_changes
from review_loop.testing.git_repo import git_commit_all, init_git_repo, run_git_command


def test_python_ast_signatures_constants_and_boundary_decoder_suppressions(tmp_path: Path) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "AGENTS.md").write_text("# AGENTS.md\n", encoding="utf-8")
  (repo / "tarski.toml").write_text(
    '[general]\nagents_md_path = "AGENTS.md"\nagents_md_soft_max_bytes = 15000\n'
    "agents_md_hard_max_bytes = 22000\n"
    "max_dir_stems = 12\nmax_doc_fence_columns = 100\n"
    'waivers_path = "tarski_waivers.toml"\n\n'
    '[framework_topology]\nallowed_suppression_paths = ["tools/ci/decoders.py"]\n',
    encoding="utf-8",
  )
  workflows_dir = repo / ".github" / "workflows"
  workflows_dir.mkdir(parents=True)
  (workflows_dir / "ci.yaml").write_text("name: CI\non:\n  pull_request:\n", encoding="utf-8")
  git_commit_all(repo, "init")

  run_git_command(repo, "switch", "-c", "scan-python")
  (repo / "AGENTS.md").write_text(
    "Mention #[expect(foo)] and oxlint-disable in prose only.\n", encoding="utf-8"
  )
  decoders_dir = repo / "tools" / "ci"
  decoders_dir.mkdir(parents=True)
  (decoders_dir / "decoders.py").write_text(
    "import json\ndef load_json(raw: str) -> object:\n"
    "  _ = raw  # pyright: ignore[reportAny, reportGeneralTypeIssues]\n"
    "  return json.loads(raw)  # pyright: ignore[reportAny]\n",
    encoding="utf-8",
  )
  (repo / "tool_api.py").write_text(
    '"""Docstring example with fake pragma: run()  # noqa: S603"""\n'
    "# Retire legacy noqa comments from prose without triggering suppression counts.\n"
    "import pathlib\nfrom tools import core\n"
    'CHECKLIST_PATH: str = ".agents/skills/checklist.md"  # trailing comment\n'
    "MIN_RETRY_OFFSET = -5\n"
    'FAKE_TOKEN = "#[expect(not_rust)"\n'
    "class PublicModel:\n  def build(\n    self,\n    count: int,\n"
    "  ) -> str:\n    return str(count)\n"
    "class _PrivateHelper:\n  def hidden(self) -> None:\n    return None\n"
    "def run_check(\n  target: str,\n) -> bool:\n  return bool(target)  # noqa: S603\n"
    "def suppressed() -> int:\n  return 1  # type: ignore[return-value]\n",
    encoding="utf-8",
  )
  (repo / "testing").mkdir(parents=True, exist_ok=True)
  (repo / "testing" / "repo_fixture.py").write_text(
    "def make_repo() -> None:\n  return None\n", encoding="utf-8"
  )
  git_commit_all(repo, "Add python specimens")

  bundle = collect_changes("main...", repo_root=repo)
  digest = build_structural_digest(bundle, repo_root=repo)

  assert digest.governance_delta.get("python_boundary_decoders") == 1
  assert digest.governance_delta.get("python_suppressions") == 3
  assert digest.governance_delta.get("rust_expect") is None
  assert any("def PublicModel.build(" in s for s in digest.pub_signature_deltas)
  assert any("def run_check(target: str) -> bool" in s for s in digest.pub_signature_deltas)
  assert not any("hidden" in s for s in digest.pub_signature_deltas)
  assert not any("make_repo" in s for s in digest.pub_signature_deltas)
  assert any("CHECKLIST_PATH = '.agents/skills/checklist.md'" in c for c in digest.peer_constants)
  assert any("MIN_RETRY_OFFSET = -5" in c for c in digest.peer_constants)

  assert collect_workflow_triggers(["README.md"], repo) == ()
  assert collect_workflow_triggers(["justfile"], repo) == ("ci.yaml: on=[pull_request]",)
