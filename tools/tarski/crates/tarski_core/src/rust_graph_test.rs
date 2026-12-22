use std::collections::BTreeSet;

use super::{RustGraphChecks, check_rust_packages, collect_rust_mod_import_pairs};
use crate::diagnostics::{LintError, RepoPath};
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

#[test]
fn detects_intra_crate_mod_cycles_collects_pairs_and_folds_pure_facades() {
  let archive = r#"
-- crates/facade/Cargo.toml --
[package]
name = "facade"
version = "0.1.0"
edition = "2024"
-- crates/facade/src/lib.rs --
mod hub;
pub use self::hub::run;
-- crates/facade/src/hub.rs --
mod child;
pub use self::child::run;
-- crates/facade/src/hub/child.rs --
use super::run as _;
pub fn run() -> u32 {
  1
}
-- crates/cyclic/Cargo.toml --
[package]
name = "cyclic"
version = "0.1.0"
edition = "2024"
-- crates/cyclic/src/lib.rs --
pub mod alpha;
pub mod beta;
-- crates/cyclic/src/alpha.rs --
use crate::beta::two;
pub fn one() -> u32 {
  two()
}
-- crates/cyclic/src/beta.rs --
use crate::alpha::one;
pub fn two() -> u32 {
  one()
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));

  let mut diags = Vec::new();
  check_rust_packages(
    &vfs,
    RustGraphChecks { mod_cycles: true, visibility_and_deps: false },
    &mut diags,
  )
  .expect("check cycles");
  assert_eq!(diags.len(), 1, "{diags:?}");
  assert_eq!(diags[0].rule, "rust-mod-cycle");
  assert!(diags[0].message.contains("crates/cyclic"), "{diags:?}");

  let mut pairs = BTreeSet::new();
  collect_rust_mod_import_pairs(&vfs, &mut pairs);
  assert!(
    pairs.contains(&(
      RepoPath::new("crates/cyclic/src/alpha.rs"),
      RepoPath::new("crates/cyclic/src/beta.rs"),
    )),
    "{pairs:?}"
  );
}

#[test]
fn check_file_reports_rust_mod_cycle_on_all_participants_and_ignores_unrelated_sibling() {
  let archive = r#"
-- tarski.toml --
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
max_directory_stems = 12
max_doc_fence_columns = 100
waivers_path = "tarski_waivers.toml"
-- crates/cyclic/Cargo.toml --
[package]
name = "cyclic"
version = "0.1.0"
edition = "2024"
-- crates/cyclic/src/lib.rs --
pub mod alpha;
pub mod beta;
pub mod gamma;
-- crates/cyclic/src/alpha.rs --
use crate::beta::two;
pub fn one() -> u32 {
  two()
}
-- crates/cyclic/src/alpha_test.rs --
#[test]
fn ok() {}
-- crates/cyclic/src/beta.rs --
use crate::alpha::one;
pub fn two() -> u32 {
  one()
}
-- crates/cyclic/src/beta_test.rs --
#[test]
fn ok() {}
-- crates/cyclic/src/gamma.rs --
pub fn leaf() -> u32 {
  42
}
-- crates/cyclic/src/gamma_test.rs --
#[test]
fn ok() {}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let cfg = crate::config::load_config_from_vfs(&vfs).expect("load cfg");

  let alpha = RepoPath::new("crates/cyclic/src/alpha.rs");
  let beta = RepoPath::new("crates/cyclic/src/beta.rs");
  let gamma = RepoPath::new("crates/cyclic/src/gamma.rs");

  let alpha_diags = crate::check_file(&vfs, &cfg, &alpha).expect("alpha check_file");
  let alpha_cycle = alpha_diags
    .iter()
    .find(|d| d.rule == "rust-mod-cycle")
    .unwrap_or_else(|| panic!("expected rust-mod-cycle on alpha.rs: {alpha_diags:?}"));
  assert_eq!(alpha_cycle.file, alpha);
  assert_eq!(alpha_cycle.waiver_target, None);

  let beta_diags = crate::check_file(&vfs, &cfg, &beta).expect("beta check_file");
  let beta_cycle = beta_diags
    .iter()
    .find(|d| d.rule == "rust-mod-cycle")
    .unwrap_or_else(|| panic!("expected rust-mod-cycle on beta.rs: {beta_diags:?}"));
  assert_eq!(beta_cycle.file, beta);
  assert_eq!(beta_cycle.waiver_target.as_ref(), Some(&alpha));

  let gamma_diags = crate::check_file(&vfs, &cfg, &gamma).expect("gamma check_file");
  assert!(
    !gamma_diags.iter().any(|d| d.rule == "rust-mod-cycle"),
    "unrelated sibling must not receive rust-mod-cycle: {gamma_diags:?}"
  );
}

#[test]
fn check_file_isolates_malformed_enclosing_cargo_toml_when_checking_rs_buffer() {
  let archive = r#"
-- tarski.toml --
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
max_directory_stems = 12
max_doc_fence_columns = 100
waivers_path = "tarski_waivers.toml"
-- crates/demo/Cargo.toml --
[package
name = "demo"
-- crates/demo/src/lib.rs --
#[derive(Debug, Clone)]
pub struct Item;
-- crates/demo/src/lib_test.rs --
#[test]
fn ok() {}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let cfg = crate::config::load_config_from_vfs(&vfs).expect("load cfg");

  let lib_rs = RepoPath::new("crates/demo/src/lib.rs");
  let cargo_toml = RepoPath::new("crates/demo/Cargo.toml");

  let rs_diags = crate::check_file(&vfs, &cfg, &lib_rs)
    .expect("malformed peer Cargo.toml must not abort .rs AST checks");
  assert!(
    rs_diags.iter().any(|d| d.rule == "rust-derive-sorted" && d.file == lib_rs),
    "expected rust-derive-sorted on lib.rs despite broken Cargo.toml: {rs_diags:?}"
  );

  assert!(
    matches!(
      crate::check_file(&vfs, &cfg, &cargo_toml),
      Err(LintError::Parse { ref path, .. }) if path == &cargo_toml
    ),
    "checking malformed Cargo.toml directly must still return LintError::Parse"
  );

  let valid_cargo_with_bad_rs = vfs
    .with_overlay(
      &cargo_toml,
      b"[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".to_vec(),
    )
    .with_overlay(&lib_rs, vec![0xff, 0xfe]);
  let cargo_diags = crate::check_file(&valid_cargo_with_bad_rs, &cfg, &cargo_toml)
    .expect("non-UTF-8 peer .rs must not abort check_file on a valid Cargo.toml");
  assert!(cargo_diags.is_empty(), "{cargo_diags:?}");
}
