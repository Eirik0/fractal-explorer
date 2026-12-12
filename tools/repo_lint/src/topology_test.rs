use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::check_topology;
use crate::config::{GeneralConfig, RepoLintConfig, StrataConfig, TopologyConfig, parse_txtar};

#[test]
fn detects_mod_cycles_cross_stratum_imports_missing_tests_and_broken_links() {
  let archive = r#"
-- AGENTS.md --
See [missing](./docs/does_not_exist.md).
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
-- fractal-explorer-ui/src/index.ts --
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
    },
    strata: StrataConfig {
      s0: vec!["tools/**".to_owned()],
      s1: vec!["crates/**".to_owned(), "fractal-explorer-ui/**".to_owned()],
      s2: vec!["AGENTS.md".to_owned(), "docs/**".to_owned()],
    },
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::new(),
      host_packages: BTreeSet::new(),
      peer_family_dirs: BTreeSet::new(),
      s1_crate_allowed_deps: allowed_deps,
      s2_smoke_tests: BTreeSet::new(),
      shell_entrypoints: BTreeSet::new(),
    },
    thresholds: Vec::new(),
    contracts: Vec::new(),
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
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn enforces_unclassified_strata_named_facades_tsconfig_exclusions_and_semver_parity() {
  let archive = r#"
-- mystery_root_file.txt --
unclassified
-- Cargo.toml --
[workspace]
members = ["crates/facade"]
exclude = []
-- crates/facade/Cargo.toml --
[package]
name = "facade"
version = "0.1.0"
edition = "2024"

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
-- fractal-explorer-ui/tsconfig.json --
{
  "include": ["src/**/*"],
  "exclude": ["src/**/*.test.ts"]
}
-- fractal-explorer-ui/src/widget.ts --
export interface Widget { readonly id: number; }
-- fractal-explorer-ui/src/widget_test.ts --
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
  let files = parse_txtar(archive);
  let temp = std::env::temp_dir().join(format!("repo_lint_topology_ext_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  for (rel, body) in &files {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }

  let mut allowed_deps = BTreeMap::new();
  allowed_deps.insert("facade".to_owned(), BTreeSet::new());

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
    },
    strata: StrataConfig {
      s0: vec![
        ".github/**".to_owned(),
        "Cargo.toml".to_owned(),
        "mise.toml".to_owned(),
        "rust-toolchain.toml".to_owned(),
        "tools/**".to_owned(),
      ],
      s1: vec!["crates/**".to_owned(), "fractal-explorer-ui/**".to_owned()],
      s2: vec!["AGENTS.md".to_owned(), "docs/**".to_owned()],
    },
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::new(),
      host_packages: BTreeSet::new(),
      peer_family_dirs: BTreeSet::new(),
      s1_crate_allowed_deps: allowed_deps,
      s2_smoke_tests: BTreeSet::new(),
      shell_entrypoints: BTreeSet::new(),
    },
    thresholds: Vec::new(),
    contracts: Vec::new(),
  };

  let paths: Vec<String> = files.keys().cloned().collect();
  let diags = check_topology(&temp, &cfg, &paths).expect("topology");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("unclassified-stratum"), "missing unclassified-stratum: {diags:?}");
  assert!(rules.contains("stratum-isolation"), "missing root exclude isolation: {diags:?}");
  assert!(rules.contains("s1-dependency-bound"), "missing target dep bound: {diags:?}");
  assert!(rules.contains("prod-test-exclusion"), "missing *_test.ts leak: {diags:?}");
  assert!(rules.contains("toolchain-parity"), "missing semver parity: {diags:?}");
  assert!(!rules.contains("rust-mod-cycle"), "named pure facade falsely reported cycle: {diags:?}");
  drop(fs::remove_dir_all(&temp));
}
