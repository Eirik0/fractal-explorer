use std::collections::BTreeSet;
use std::fs;

use super::check_target_dag_and_portability;
use crate::config::{
  GeneralConfig,
  ProjectIdentityConfig,
  RepoLintConfig,
  Stratum,
  TargetSpec,
  parse_txtar,
};

#[test]
fn validates_target_dag_cycles_strata_cargo_python_sync_and_project_portability() {
  let archive = r#"
-- Cargo.toml --
[workspace]
members = ["crates/app_core", "crates/app_engine"]
exclude = ["tools/repo_lint"]
-- crates/app_core/Cargo.toml --
[package]
name = "app_core"
version = "0.1.0"
edition = "2024"
-- crates/app_core/src/lib.rs --
pub const READY: bool = true;
-- crates/app_engine/Cargo.toml --
[package]
name = "app_engine"
version = "0.1.0"
edition = "2024"

[dependencies]
app_core = { path = "../app_core" }
-- crates/app_engine/src/lib.rs --
pub use app_core::READY;
-- tools/a/helper.py --
PROJECT_LITERAL = "demo_widget_secret"
-- tools/a/stray_crate/Cargo.toml --
[package]
name = "stray_tool"
version = "0.1.0"
edition = "2024"
-- tools/a/stray_crate/src/lib.rs --
pub const STRAY: u8 = 1;
-- tools/b/consumer.py --
"""
import tools.unimported
"""
from tools.a import (
  helper,
)
VALUE = helper.PROJECT_LITERAL
-- tools/dictionaries/domain.txt --
demo_widget_allowed_in_exempt_dictionary
"#;
  let files = parse_txtar(archive);
  let temp = std::env::temp_dir().join(format!("repo_lint_target_dag_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  for (rel, body) in &files {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }

  let cfg = RepoLintConfig {
    general: GeneralConfig {
      project_manifest_path: "project.toml".to_owned(),
      ..GeneralConfig::default()
    },
    project: ProjectIdentityConfig {
      banned_project_identifiers: vec!["demo_widget".to_owned()],
      portable_exempt_paths: vec!["tools/dictionaries/**".to_owned()],
      ui_bundle_dir: None,
    },
    portable_roots: vec!["tools/**".to_owned()],
    targets: vec![
      TargetSpec {
        deps: vec!["tool-b".to_owned()],
        id: "tool-a".to_owned(),
        paths: vec!["tools/a/**".to_owned(), "tools/dictionaries/**".to_owned()],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        artifact_deps: vec!["tool-a".to_owned()],
        id: "tool-b".to_owned(),
        paths: vec!["tools/b/**".to_owned()],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/app_core/Cargo.toml".to_owned()),
        cargo_package: Some("app_core".to_owned()),
        deps: vec!["tool-a".to_owned()],
        id: "app-core".to_owned(),
        paths: vec!["crates/app_core/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/app_engine/Cargo.toml".to_owned()),
        cargo_package: Some("app_engine".to_owned()),
        id: "app-engine".to_owned(),
        paths: vec!["crates/app_engine/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
    ],
    ..RepoLintConfig::default()
  };

  let paths: Vec<String> = files.keys().cloned().collect();
  let file_set: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
  let mut diags = Vec::new();
  check_target_dag_and_portability(&temp, &cfg, &paths, &file_set, &mut diags).expect("dag check");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();

  assert!(
    rules.contains("target-dag-cycle"),
    "expected cycle across deps + artifact_deps in tool-a <-> tool-b: {diags:?}"
  );
  assert!(rules.contains("target-dag-stratum"), "expected S1 -> S0 deps stratum error: {diags:?}");
  assert!(rules.contains("target-dag-unowned"), "expected unowned root Cargo.toml hit: {diags:?}");
  assert_eq!(
    diags
      .iter()
      .filter(|d| d.rule == "target-dag-unowned")
      .map(|d| d.file.as_str())
      .collect::<Vec<_>>(),
    vec!["Cargo.toml"],
    "expected only Cargo.toml to be unowned: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.rule == "target-dag-cargo-sync" && d.message.contains("app-engine")),
    "expected missing app-engine -> app-core deps edge: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.rule == "target-dag-cargo-sync" && d.message.contains("stray_tool")),
    "expected unregistered S0 crate stray_tool to trigger target-dag-cargo-sync: {diags:?}"
  );
  assert!(
    rules.contains("target-dag-python-sync"),
    "expected missing tool-b -> tool-a deps edge (artifact_deps does not satisfy Python import): {diags:?}"
  );
  assert_eq!(
    diags.iter().filter(|d| d.rule == "project-portability").count(),
    1,
    "expected portability hit only on tools/a/helper.py (not exempt dictionary): {diags:?}"
  );
  drop(fs::remove_dir_all(&temp));
}
