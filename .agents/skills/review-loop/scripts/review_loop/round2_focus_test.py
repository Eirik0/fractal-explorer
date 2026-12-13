"""Unit tests for language- and crate-scoped Round-2 1-hop reverse-import expansion."""

from pathlib import Path

from review_loop.digest import build_structural_digest
from review_loop.git_diff import collect_changes
from review_loop.git_test_support import git_commit_all, init_git_repo, run_git_cmd
from review_loop.round2_focus import expand_round2_routing_files


def test_scopes_1hop_importers_by_language_package_and_crate_without_cross_crate_stem_leaks(
  tmp_path: Path,
) -> None:
  repo = init_git_repo(tmp_path)
  (repo / "tools" / "audit_cli" / "src").mkdir(parents=True)
  (repo / "tools" / "audit_cli" / "Cargo.toml").write_text(
    '[package]\nname = "audit_cli"\nversion = "0.1.0"\n', encoding="utf-8"
  )
  (repo / "tools" / "audit_cli" / "src" / "config.rs").write_text(
    "pub const LIMIT: usize = 10;\n", encoding="utf-8"
  )
  (repo / "tools" / "audit_cli" / "src" / "main.rs").write_text(
    "mod config;\nfn main() { let _ = config::LIMIT; }\n", encoding="utf-8"
  )

  (repo / "crates" / "app_engine" / "src").mkdir(parents=True)
  (repo / "crates" / "app_engine" / "Cargo.toml").write_text(
    '[package]\nname = "app_engine"\nversion = "0.1.0"\n', encoding="utf-8"
  )
  (repo / "crates" / "app_engine" / "src" / "config.rs").write_text(
    "pub struct EngineCfg;\n", encoding="utf-8"
  )
  (repo / "crates" / "app_engine" / "src" / "lib.rs").write_text(
    "mod config;\npub use self::config::EngineCfg;\n", encoding="utf-8"
  )

  (repo / "tools" / "ci").mkdir(parents=True)
  (repo / "tools" / "ci" / "config.py").write_text("VALUE = 1\n", encoding="utf-8")
  (repo / "tools" / "ci" / "detect.py").write_text(
    "from tools.ci import config\nX = config.VALUE\n", encoding="utf-8"
  )
  (repo / "tools" / "linters").mkdir(parents=True)
  (repo / "tools" / "linters" / "rule_test.ts").write_text(
    'import { read } from "./other.ts";\nconst config = read();\n', encoding="utf-8"
  )
  git_commit_all(repo, "init")

  run_git_cmd(repo, "switch", "-c", "scoped-focus")
  (repo / "tools" / "audit_cli" / "src" / "config.rs").write_text(
    "pub const LIMIT: usize = 12;\n", encoding="utf-8"
  )
  (repo / "tools" / "ci" / "config.py").write_text("VALUE = 2\n", encoding="utf-8")

  bundle = collect_changes("main...", repo_root=repo)
  digest = build_structural_digest(bundle, repo_root=repo)
  tracked = [
    "tools/audit_cli/Cargo.toml",
    "tools/audit_cli/src/config.rs",
    "tools/audit_cli/src/main.rs",
    "crates/app_engine/Cargo.toml",
    "crates/app_engine/src/config.rs",
    "crates/app_engine/src/lib.rs",
    "tools/ci/config.py",
    "tools/ci/detect.py",
    "tools/linters/rule_test.ts",
  ]
  routing, focus = expand_round2_routing_files(
    ["tools/audit_cli/src/config.rs", "tools/ci/config.py"],
    bundle,
    digest,
    tracked,
    repo_root=repo,
  )

  assert routing == [
    "tools/audit_cli/src/config.rs",
    "tools/audit_cli/src/main.rs",
    "tools/ci/config.py",
    "tools/ci/detect.py",
  ]
  assert "crates/app_engine/src/lib.rs" not in focus
  assert "tools/linters/rule_test.ts" not in focus
