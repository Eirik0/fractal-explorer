"""Unit tests for Target-DAG check and fix node compilation in `tools.tasks.check.graph`."""

import json
import os
from pathlib import Path

import pytest

from tools.ci import config
from tools.tasks.check import cache, graph


@pytest.mark.live_repo
def test_build_check_nodes_adapts_live_ci_config_and_external_tarski_override(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  live_config = config.load_config()
  all_files, dir_digest = cache.walk_repo_tree(config.REPO_ROOT)
  external_tarski = tmp_path / "custom dir" / "tarski-bin"
  external_tarski.parent.mkdir(parents=True)
  external_tarski.write_text("prebuilt", encoding="utf-8")

  nodes = graph.build_check_nodes(
    live_config,
    config.REPO_ROOT,
    all_files,
    external_tarski,
    dir_digest=dir_digest,
  )
  by_id = {n.id: n for n in nodes}
  assert {
    "check-ci",
    "check-embed",
    "check-lint-python-ast",
    "check-lint-wasm",
    "check-doc-rust",
  } <= set(by_id)
  assert ".github/workflows/cache-warm.yaml" in by_id["check-ci"].input_files
  assert ".github/workflows/release.yaml" in by_id["check-ci"].input_files
  assert "rust-toolchain.toml" in by_id["check-ci"].input_files
  assert {
    "check-bundle",
    "check-miri",
    "check-deep-native",
    "check-deep-wasm",
    "check-deep-browser",
    "check-mutants",
    "check-mutants-tarski",
  }.isdisjoint(by_id)

  for node in nodes:
    assert set(node.needs) <= set(by_id)

  cargo_tarski = graph.resolve_cargo_tarski_path(config.REPO_ROOT)
  assert cargo_tarski in by_id["check-tarski"].expected_outputs
  assert external_tarski not in by_id["check-tarski"].expected_outputs
  assert any(token.startswith("tarski_bin=") for token in by_id["check-lint-ts-ast"].extra_tokens)
  assert not any(
    token.startswith("tarski_bin=")
    for check_id in ("check-lint-ts", "check-lint-markdown")
    for token in by_id[check_id].extra_tokens
  )
  assert "check-tarski" in by_id["check-architecture"].needs
  assert "check-tarski" in by_id["check-lint-ts-ast"].needs
  assert "check-tarski" not in by_id["check-lint-ts"].needs
  assert {
    config.REPO_ROOT / graph.VSIX_ENTRY_PATH,
    config.REPO_ROOT / graph.VSIX_BUILD_INFO_PATH,
  } <= set(by_id["check-types-ts"].expected_outputs)
  assert any(p.suffix == ".vsix" for p in by_id["check-tests-vsix"].expected_outputs)
  assert "check-types-ts" in by_id["check-tests-vsix"].needs
  assert by_id["check-tests-vsix"].skip_vsix_tsc_if_built is True

  embed = by_id["check-embed"]
  assert not any(
    command.startswith("cargo build ") and " --release " in command for command in embed.commands
  )
  assert any(p.name == "index.html" for p in embed.expected_outputs)
  assert all(" --offline " in command for command in by_id["check-deny"].commands)

  assert by_id["check-lint-ts"].commands == ("npx oxlint .", "npx knip", "npx knip --production")
  lint_ts_ast = by_id["check-lint-ts-ast"]
  assert len(lint_ts_ast.commands) == 1
  assert lint_ts_ast.commands[0].endswith(" check --domain=ts")
  assert {"project.toml", "tarski.toml"} <= set(lint_ts_ast.input_files)

  arch = by_id["check-architecture"]
  assert len(arch.commands) == 1
  assert arch.commands[0].endswith(" check --domain=topology,proofs")
  assert any(token.startswith("dir=") for token in arch.extra_tokens)


@pytest.mark.live_repo
def test_build_deep_nodes_selects_tier2_jobs_and_marks_tarski_consumers(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  live_config = config.load_config()
  all_files, dir_digest = cache.walk_repo_tree(config.REPO_ROOT)
  external_tarski = tmp_path / "custom dir" / "tarski-bin"
  external_tarski.parent.mkdir(parents=True)
  external_tarski.write_text("prebuilt", encoding="utf-8")

  deep_nodes = graph.build_deep_nodes(
    live_config,
    config.REPO_ROOT,
    all_files,
    external_tarski,
    dir_digest=dir_digest,
  )
  deep_by_id = {n.id: n for n in deep_nodes}
  declared_deep_ids = {j.id for j in live_config.jobs if j.tier == "deep"}
  assert set(deep_by_id) == declared_deep_ids
  assert declared_deep_ids == {
    "check-miri",
    "check-deep-native",
    "check-deep-wasm",
    "check-deep-browser",
  }
  assert deep_by_id["check-miri"].uses_tarski is False
  assert deep_by_id["check-deep-native"].uses_tarski is True
  assert deep_by_id["check-deep-wasm"].uses_tarski is True
  assert deep_by_id["check-deep-browser"].uses_tarski is False
  assert deep_by_id["check-deep-browser"].needs == ("check-deep-wasm",)
  for node in deep_nodes:
    if node.id != "check-deep-browser":
      assert node.needs == ()


@pytest.mark.live_repo
def test_build_fix_stages_orders_four_stages_and_ignores_commented_contracts(
  tmp_path: Path,
) -> None:
  live_config = config.load_config()
  all_files, _ = cache.walk_repo_tree(config.REPO_ROOT)
  tarski_bin = graph.resolve_cargo_tarski_path(config.REPO_ROOT)

  stages = graph.build_fix_stages(live_config, config.REPO_ROOT, all_files, tarski_bin)
  assert len(stages) == 4
  s1_ids = {n.id for n in stages[0]}
  s2_ids = {n.id for n in stages[1]}
  s3_ids = {n.id for n in stages[2]}
  s4_ids = {n.id for n in stages[3]}

  assert s1_ids == {"fix-contracts", "fix-ci"}
  fix_ci = next(n for n in stages[0] if n.id == "fix-ci")
  assert ".github/workflows/cache-warm.yaml" in fix_ci.input_files
  assert ".github/workflows/release.yaml" in fix_ci.input_files
  assert s2_ids == {"fix-lint-tarski"}
  assert {
    "fix-lint-ts",
    "fix-lint-markdown",
    "fix-lint-python",
    "fix-lint-rust-s1",
    "fix-lint-rust-s0",
  } <= s3_ids
  assert {
    "fix-format-oxfmt",
    "fix-format-python",
    "fix-format-toml",
    "fix-format-rust-s1",
    "fix-format-rust-s0",
  } <= s4_ids

  comment_only = tmp_path / "comment_repo"
  comment_only.mkdir()
  (comment_only / "project.toml").write_text("# [[contracts]] commented out\n", encoding="utf-8")
  no_contract_stages = graph.build_fix_stages(live_config, comment_only, all_files, tarski_bin)
  assert {n.id for n in no_contract_stages[0]} == {"fix-ci"}

  rust_only = graph.build_fix_stages(
    live_config, config.REPO_ROOT, all_files, tarski_bin, rust_only=True
  )
  assert len(rust_only) == 1
  rust_map = {n.id: n for n in rust_only[0]}
  assert set(rust_map) == {"fix-lint-rust-s1", "fix-lint-rust-s0"}
  assert rust_map["fix-lint-rust-s1"].clippy_fix is not None
  assert rust_map["fix-lint-rust-s1"].clippy_fix[0] is None
  assert "--features" in rust_map["fix-lint-rust-s1"].clippy_fix[1]
  assert rust_map["fix-lint-rust-s0"].clippy_fix == (graph.TARSKI_MANIFEST_PATH, ())


def test_parse_machine_applicable_packages_and_feature_scoping(tmp_path: Path) -> None:
  manifest = tmp_path / "Cargo.toml"
  manifest.write_text('[package]\nname = "manifest_pkg"\nversion = "0.1.0"\n', encoding="utf-8")

  records = [
    "non-json build line",
    json.dumps({"reason": "compiler-artifact", "package_id": "ignored"}),
    json.dumps(
      {
        "reason": "compiler-message",
        "package_id": "path+file:///repo/crates/alpha#alpha_pkg@0.1.0",
        "message": {
          "level": "warning",
          "rendered": "warning: collapsible if\n",
          "spans": [{"suggestion_applicability": "MachineApplicable"}],
          "children": [],
        },
      }
    ),
    json.dumps(
      {
        "reason": "compiler-message",
        "package_id": "path+file:///repo/crates/same_dir_pkg#0.2.0",
        "message": {
          "level": "warning",
          "rendered": "warning: cargo 1.77 package_id\n",
          "spans": [{"suggestion_applicability": "MachineApplicable"}],
          "children": [],
        },
      }
    ),
    json.dumps(
      {
        "reason": "compiler-message",
        "manifest_path": str(manifest),
        "message": {
          "level": "warning",
          "rendered": "warning: nested help\n",
          "spans": [],
          "children": [{"spans": [{"suggestion_applicability": "MachineApplicable"}]}],
        },
      }
    ),
    json.dumps(
      {
        "reason": "compiler-message",
        "package_id": "manual_pkg 0.1.0 (path+file:///repo/crates/manual)",
        "message": {
          "level": "error",
          "rendered": "error: non-machine lint\n",
          "spans": [{"suggestion_applicability": "MaybeIncorrect"}],
          "children": [],
        },
      }
    ),
  ]
  packages, rendered = graph.parse_machine_applicable_packages("\n".join(records))
  assert packages == ("alpha_pkg", "manifest_pkg", "same_dir_pkg")
  assert rendered == (
    "warning: collapsible if",
    "warning: cargo 1.77 package_id",
    "warning: nested help",
    "error: non-machine lint",
  )

  features = ("--features", "engine_pkg/deep-tests,shared_flag", "--features=other_pkg/extra")
  assert graph.scope_clippy_features_for_package(features, "leaf_pkg") == (
    "--features",
    "shared_flag",
  )
  assert (
    graph.scope_clippy_features_for_package(("--features", "engine_pkg/deep-tests"), "leaf_pkg")
    == ()
  )
  assert graph.scope_clippy_features_for_package(
    ("--features", "engine_pkg/deep-tests"), "engine_pkg"
  ) == ("--features", "engine_pkg/deep-tests")


def test_resolve_local_and_cargo_tarski_paths_honor_env_overrides(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  monkeypatch.delenv("TARSKI_BIN", raising=False)
  monkeypatch.delenv("CARGO_TARGET_DIR", raising=False)
  exe_name = "tarski.exe" if os.name == "nt" else "tarski"
  default_path = tmp_path / "tools" / "tarski" / "target" / "debug" / exe_name
  assert graph.resolve_local_tarski_path(tmp_path) == default_path
  assert graph.resolve_cargo_tarski_path(tmp_path) == default_path

  monkeypatch.setenv("CARGO_TARGET_DIR", "custom-target")
  custom_cargo = tmp_path / "custom-target" / "debug" / exe_name
  assert graph.resolve_local_tarski_path(tmp_path) == custom_cargo
  assert graph.resolve_cargo_tarski_path(tmp_path) == custom_cargo

  monkeypatch.setenv("TARSKI_BIN", "prebuilt/my-tarski")
  assert graph.resolve_local_tarski_path(tmp_path) == tmp_path / "prebuilt" / "my-tarski"
  assert graph.resolve_cargo_tarski_path(tmp_path) == custom_cargo
