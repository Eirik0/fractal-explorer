use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::check_topology;
use crate::config::{
  ContractSpec,
  GeneralConfig,
  RepoLintConfig,
  Stratum,
  TargetSpec,
  TopologyConfig,
  collect_directory_stems,
  parse_txtar,
};

const EXT_TOPOLOGY_ARCHIVE: &str = r#"
-- mystery_root_file.txt --
unclassified
-- Cargo.toml --
[workspace]
members = ["crates/base", "crates/facade"]
exclude = []

[workspace.dependencies]
base = { path = "crates/base" }
-- crates/base/Cargo.toml --
[package]
name = "base"
version = "0.1.0"
edition = "2024"
-- crates/base/src/lib.rs --
pub struct Base;
-- crates/facade/Cargo.toml --
[package]
name = "facade"
version = "0.1.0"
edition = "2024"

[dependencies]
base = { workspace = true }

[target.'cfg(unix)'.dependencies]
libc = "0.2"
-- crates/facade/src/lib.rs --
pub mod left;
pub mod right;
pub use self::{left::LeftItem, right::RightItem};
-- crates/facade/src/left.rs --
pub struct LeftItem;
-- crates/facade/src/right.rs --
use crate::LeftItem;
pub struct RightItem(pub LeftItem);
-- web-ui/tsconfig.json --
{
  "include": ["src/**/*"],
  "exclude": ["src/**/*.test.ts"]
}
-- web-ui/src/widget.ts --
export interface Widget { readonly id: number; }
-- web-ui/src/widget_test.ts --
export const check = 1;
-- rust-toolchain.toml --
[toolchain]
channel = "stable"
-- mise.toml --
[tools]
"aqua:EmbarkStudios/cargo-deny" = "0.22.3"
"aqua:astral-sh/uv" = "0.13.13"
"aqua:casey/just" = "1.59.0"
"aqua:nextest-rs/nextest/cargo-nextest" = "0.9.152"
"core:node" = "26.13.1"
"core:python" = "3.15.3"
-- .github/ci.toml --
[env]
NODE_VERSION = "26.13.1"
PYTHON_VERSION = "3.15.3"
UV_VERSION = "0.13.0"

[toolchains.cargo-deny]
with = { tool = "cargo-deny@0.22.3" }
[toolchains.cargo-nextest]
with = { tool = "cargo-nextest@0.9.152" }
[toolchains.just]
with = { tool = "just@1.59.0" }
"#;

#[test]
fn detects_mod_cycles_cross_stratum_imports_missing_tests_and_broken_links() {
  let archive = r#"
-- AGENTS.md --
See [missing](./docs/does_not_exist.md).
-- README.md --
See [missing-readme](./docs/readme_missing.md).
-- .agents/review_overlay.md --
See [missing-overlay](./overlay_missing.md).
-- crates/core/Cargo.toml --
[package]
name = "core"
version = "0.1.0"
edition = "2024"

[dependencies]
tokio = "1.0"
-- crates/core/src/lib.rs --
pub mod alpha;
pub mod beta;
-- crates/core/src/alpha.rs --
use crate::beta::Beta;
pub struct Alpha(pub Beta);
pub fn compute() -> u32 { 1 }
-- crates/core/src/beta.rs --
use crate::alpha::Alpha;
pub struct Beta;
pub fn helper(_a: &Alpha) -> u32 { 2 }
-- web-ui/src/index.ts --
import { tool } from "../../tools/linters/helper.ts";
export const x = tool;
-- tools/linters/helper.ts --
export const tool = 1;
-- tools/linters/stray.js --
export const bad = 1;
"#;
  let files = parse_txtar(archive);
  let temp = std::env::temp_dir().join(format!("repo_lint_topology_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  for (rel, body) in &files {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }

  let mut allowed_deps = BTreeMap::new();
  allowed_deps.insert("core".to_owned(), BTreeSet::new());

  let cfg = RepoLintConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["utils".to_owned()],
      baseline_path: "repo_lint_baseline.json".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 100,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: "project.toml".to_owned(),
    },
    targets: vec![
      TargetSpec {
        id: "linters".to_owned(),
        paths: vec!["tools/**".to_owned()],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/core/Cargo.toml".to_owned()),
        cargo_package: Some("core".to_owned()),
        id: "core".to_owned(),
        paths: vec!["crates/core/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "ui".to_owned(),
        paths: vec!["web-ui/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "governance".to_owned(),
        paths: vec![
          ".agents/**".to_owned(),
          "AGENTS.md".to_owned(),
          "README.md".to_owned(),
          "docs/**".to_owned(),
        ],
        stratum: Stratum::S2,
        ..TargetSpec::default()
      },
    ],
    topology: TopologyConfig { s1_crate_allowed_deps: allowed_deps, ..TopologyConfig::default() },
    ..RepoLintConfig::default()
  };

  let paths: Vec<String> = files.keys().cloned().collect();
  let diags = check_topology(&temp, &cfg, &paths).expect("topology");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("banned-extension"));
  assert!(rules.contains("banned-barrel"));
  assert!(rules.contains("stratum-isolation"));
  assert!(rules.contains("rust-mod-cycle"));
  assert!(rules.contains("s1-dependency-bound"));
  assert!(rules.contains("colocated-test"));
  assert!(rules.contains("markdown-links"));
  let link_files: BTreeSet<&str> =
    diags.iter().filter(|d| d.rule == "markdown-links").map(|d| d.file.as_str()).collect();
  assert!(link_files.contains("AGENTS.md"));
  assert!(link_files.contains("README.md"));
  assert!(link_files.contains(".agents/review_overlay.md"));
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn enforces_unclassified_strata_named_facades_tsconfig_exclusions_and_semver_parity() {
  let files = parse_txtar(EXT_TOPOLOGY_ARCHIVE);
  let temp = std::env::temp_dir().join(format!("repo_lint_topology_ext_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  for (rel, body) in &files {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }

  let cfg = sample_ext_topology_config();
  let paths: Vec<String> = files.keys().cloned().collect();
  let diags = check_topology(&temp, &cfg, &paths).expect("topology");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("target-dag-unowned"), "missing target-dag-unowned: {diags:?}");
  assert!(rules.contains("stratum-isolation"), "missing root exclude isolation: {diags:?}");
  assert!(rules.contains("s1-dependency-bound"), "missing target dep bound: {diags:?}");
  assert!(
    !diags.iter().any(|d| d.rule == "s1-dependency-bound" && d.message.contains("'base'")),
    "internal S1 crate `base` declared via [[targets]].deps must be allowed without s1_crate_allowed_deps: {diags:?}"
  );
  assert!(rules.contains("prod-test-exclusion"), "missing *_test.ts leak: {diags:?}");
  assert!(rules.contains("toolchain-parity"), "missing semver parity: {diags:?}");
  assert!(!rules.contains("rust-mod-cycle"), "named pure facade falsely reported cycle: {diags:?}");
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn enforces_file_budgets_with_exemptions_and_allows_multi_file_test_suite_dirs() {
  let temp = std::env::temp_dir().join(format!("repo_lint_budget_suite_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  let oversized_lines = "pub const X: u32 = 1;\n".repeat(12);
  let fixtures = [
    ("Cargo.lock", oversized_lines.as_str()),
    (".github/workflows/ci.yaml", oversized_lines.as_str()),
    ("web-ui/src/protocol_api.ts", oversized_lines.as_str()),
    ("crates/core/src/big.rs", oversized_lines.as_str()),
    ("crates/core/src/big_test.rs", "#[test]\nfn ok() {}\n"),
    ("crates/core/src/engine.rs", "pub fn run() -> u32 { 1 }\n"),
    ("crates/core/src/engine_test/cases_a.rs", "#[test]\nfn case_a() {}\n"),
    ("crates/core/src/engine_test/cases_b.rs", "#[test]\nfn case_b() {}\n"),
    ("crates/core/src/dangling_test/orphan.rs", "#[test]\nfn bad() {}\n"),
    ("web-ui/src/view.ts", "export function render(): number { return 1; }\n"),
    ("web-ui/src/view_test/fixtures.ts", "export const SAMPLE = 1;\n"),
    ("web-ui/src/panel.ts", "export function show(): number { return 1; }\n"),
    ("web-ui/src/panel_test/cases_test.ts", "export const OK = 1;\n"),
  ];
  for (rel, body) in fixtures {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }

  let cfg = RepoLintConfig {
    contracts: vec![ContractSpec {
      constants: Vec::new(),
      output: "web-ui/src/protocol_api.ts".to_owned(),
      sources: Vec::new(),
      types: Vec::new(),
    }],
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      baseline_path: "repo_lint_baseline.json".to_owned(),
      max_directory_stems: 2,
      max_doc_fence_columns: 100,
      max_file_bytes: Some(180),
      max_file_lines: Some(10),
      project_manifest_path: "project.toml".to_owned(),
      ..GeneralConfig::default()
    },
    topology: TopologyConfig {
      checked_dir_roots: BTreeSet::from(["crates/core/src".to_owned()]),
      ..TopologyConfig::default()
    },
    ..RepoLintConfig::default()
  };

  let paths: Vec<String> = fixtures.iter().map(|(p, _)| (*p).to_owned()).collect();
  let stems = collect_directory_stems(&paths, &cfg);
  assert_eq!(
    stems.get("crates/core/src"),
    Some(&BTreeSet::from(["big".to_owned(), "engine".to_owned()])),
    "multi-file `<stem>_test/` directories must not inflate parent stem counts"
  );
  assert!(!stems.contains_key("crates/core/src/engine_test"));

  let diags = check_topology(&temp, &cfg, &paths).expect("topology");
  let budget_files: Vec<&str> =
    diags.iter().filter(|d| d.rule == "file-budget").map(|d| d.file.as_str()).collect();
  assert_eq!(budget_files, vec!["crates/core/src/big.rs", "crates/core/src/big.rs"], "{diags:?}");
  assert!(
    !diags.iter().any(|d| d.rule == "colocated-test" && d.file == "crates/core/src/engine.rs"),
    "`engine_test/*.rs` must satisfy `colocated-test` for `engine.rs`: {diags:?}"
  );
  assert!(
    diags.iter().any(|d| d.rule == "colocated-test" && d.file == "web-ui/src/view.ts"),
    "TS `<stem>_test/` with only non-`*_test.ts` helper must NOT satisfy `colocated-test`: {diags:?}"
  );
  assert!(
    !diags.iter().any(|d| d.rule == "colocated-test" && d.file == "web-ui/src/panel.ts"),
    "TS `<stem>_test/*_test.ts` must satisfy `colocated-test`: {diags:?}"
  );
  let orphan_files: Vec<&str> =
    diags.iter().filter(|d| d.rule == "orphan-test").map(|d| d.file.as_str()).collect();
  assert_eq!(orphan_files, vec!["crates/core/src/dangling_test/orphan.rs"], "{diags:?}");
  assert!(!diags.iter().any(|d| d.rule == "directory-stems"), "{diags:?}");
  drop(fs::remove_dir_all(&temp));
}

fn sample_ext_topology_config() -> RepoLintConfig {
  let mut allowed_deps = BTreeMap::new();
  allowed_deps.insert("base".to_owned(), BTreeSet::new());
  allowed_deps.insert("facade".to_owned(), BTreeSet::new());
  RepoLintConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["utils".to_owned()],
      baseline_path: "repo_lint_baseline.json".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 100,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: "project.toml".to_owned(),
    },
    targets: vec![
      TargetSpec {
        id: "workspace-config".to_owned(),
        paths: vec![
          ".github/**".to_owned(),
          "Cargo.toml".to_owned(),
          "mise.toml".to_owned(),
          "rust-toolchain.toml".to_owned(),
        ],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/base/Cargo.toml".to_owned()),
        cargo_package: Some("base".to_owned()),
        id: "base".to_owned(),
        paths: vec!["crates/base/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/facade/Cargo.toml".to_owned()),
        cargo_package: Some("facade".to_owned()),
        deps: vec!["base".to_owned()],
        id: "facade".to_owned(),
        paths: vec!["crates/facade/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "ui".to_owned(),
        paths: vec!["web-ui/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
    ],
    topology: TopologyConfig {
      production_tsconfigs: vec!["web-ui/tsconfig.json".to_owned()],
      s1_crate_allowed_deps: allowed_deps,
      ..TopologyConfig::default()
    },
    ..RepoLintConfig::default()
  }
}
