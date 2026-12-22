use std::collections::BTreeSet;

use super::{check_rust_intra_crate_mod_cycles, collect_rust_mod_import_pairs};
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
  check_rust_intra_crate_mod_cycles(&vfs, &mut diags).expect("check cycles");
  assert_eq!(diags.len(), 1, "{diags:?}");
  assert_eq!(diags[0].rule, "rust-mod-cycle");
  assert!(diags[0].message.contains("crates/cyclic"), "{diags:?}");

  let mut pairs = BTreeSet::new();
  collect_rust_mod_import_pairs(&vfs, &mut pairs);
  assert!(
    pairs.contains(&(
      crate::diagnostics::RepoPath::new("crates/cyclic/src/alpha.rs"),
      crate::diagnostics::RepoPath::new("crates/cyclic/src/beta.rs"),
    )),
    "{pairs:?}"
  );
}
