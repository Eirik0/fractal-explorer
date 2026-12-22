use crate::config::TarskiConfig;
use crate::diagnostics::RepoPath;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

const TEST_ONLY_PUB_ARCHIVE: &str = r#"
-- crates/demo/Cargo.toml --
[package]
name = "demo"
version = "0.1.0"
edition = "2024"
-- crates/demo/src/lib.rs --
mod caller;
mod helpers;

pub fn entry() -> u32 {
  caller::run()
}
-- crates/demo/src/caller.rs --
use crate::helpers::{live_fn, make_iter};

macro_rules! invoke {
  ($expr:expr) => {
    $expr
  };
}

pub(crate) fn run() -> u32 {
  let _it = make_iter();
  invoke!(crate::helpers::macro_only_helper()) + live_fn()
}
-- crates/demo/src/helpers.rs --
pub(crate) struct IterHandle(pub(crate) u32);

pub(crate) fn make_iter() -> IterHandle {
  IterHandle(1)
}

pub(crate) fn live_fn() -> u32 {
  test_only_helper()
}

pub(crate) fn macro_only_helper() -> u32 {
  2
}

pub(crate) fn test_only_helper() -> u32 {
  3
}

pub(super) const TEST_ONLY_CONST: u32 = 4;

#[cfg(test)]
#[path = "helpers_test.rs"]
mod tests;
-- crates/demo/src/helpers_test.rs --
use super::{TEST_ONLY_CONST, test_only_helper};

#[test]
fn checks_helpers() {
  assert_eq!(test_only_helper() + TEST_ONLY_CONST, 7);
}
"#;

#[test]
fn flags_test_only_pub_items_while_allowing_macro_callers_and_signature_exposed_types() {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(TEST_ONLY_PUB_ARCHIVE));
  let cfg = TarskiConfig::default();

  let vfs_diags: Vec<_> = crate::check_vfs_raw(&vfs, &cfg)
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "rust-test-only-pub")
    .collect();
  assert_eq!(vfs_diags.len(), 2, "{vfs_diags:?}");
  assert!(
    vfs_diags.iter().all(|d| d.file.as_str() == "crates/demo/src/helpers.rs" && d.span.is_some())
  );
  assert!(vfs_diags.iter().any(|d| d.message.contains("`test_only_helper`")));
  assert!(vfs_diags.iter().any(|d| d.message.contains("`TEST_ONLY_CONST`")));

  let helpers_path = RepoPath::new("crates/demo/src/helpers.rs");
  let helpers_src = vfs.read_utf8(&helpers_path).expect("helpers.rs");
  let sp = vfs_diags
    .iter()
    .find(|d| d.message.contains("`test_only_helper`"))
    .expect("diag")
    .span
    .expect("span");
  assert_eq!(&helpers_src[sp.start()..sp.end()], "test_only_helper");

  let file_diags: Vec<_> = crate::check_file(&vfs, &cfg, &helpers_path)
    .expect("check_file")
    .into_iter()
    .filter(|d| d.rule == "rust-test-only-pub")
    .collect();
  assert_eq!(file_diags, vfs_diags);

  for clean_rel in ["crates/demo/src/caller.rs", "crates/demo/src/helpers_test.rs"] {
    let clean_diags: Vec<_> = crate::check_file(&vfs, &cfg, &RepoPath::new(clean_rel))
      .expect("check_file clean")
      .into_iter()
      .filter(|d| d.rule == "rust-test-only-pub")
      .collect();
    assert!(clean_diags.is_empty(), "{clean_rel}: {clean_diags:?}");
  }
}

#[test]
fn handles_grouped_reexports_enum_globs_trait_impl_assoc_types_and_inherent_bounds() {
  let archive = r#"
-- crates/demo/Cargo.toml --
[package]
name = "demo"
version = "0.1.0"
edition = "2024"
-- crates/demo/src/lib.rs --
mod enc;
mod facade;

use crate::enc::{Encode, LiveBuf};
use crate::facade::Kind::*;

pub fn entry(buf: &LiveBuf<u32>) -> u32 {
  let _out = 1u32.encode();
  buf.run();
  let _k = One;
  facade::live_reexport()
}
-- crates/demo/src/enc.rs --
pub(crate) struct LocalOut;
pub(crate) trait Encode {
  type Out;
  fn encode(self) -> Self::Out;
}
impl Encode for u32 {
  type Out = LocalOut;
  fn encode(self) -> Self::Out {
    LocalOut
  }
}

pub(crate) trait Bound {}
impl Bound for u32 {}
pub(crate) struct LiveBuf<T>(pub(crate) T);
impl<T: Bound> LiveBuf<T> {
  pub(crate) fn run(&self) {}
}
-- crates/demo/src/facade.rs --
mod sub;

pub(crate) enum Kind {
  One,
}

pub(crate) use self::sub::{live_reexport, test_only_reexport};

pub(crate) fn test_only_after_enum_glob() -> u32 {
  9
}
-- crates/demo/src/facade/sub.rs --
pub(super) fn live_reexport() -> u32 {
  1
}
pub(super) fn test_only_reexport() -> u32 {
  2
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let cfg = TarskiConfig::default();

  let diags: Vec<_> = crate::check_vfs_raw(&vfs, &cfg)
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "rust-test-only-pub")
    .collect();
  assert_eq!(diags.len(), 2, "{diags:?}");
  assert!(
    diags.iter().all(|d| d.file.as_str() == "crates/demo/src/facade.rs"),
    "enc.rs LocalOut and Bound must stay live; only facade.rs dead items flagged: {diags:?}"
  );
  assert!(diags.iter().any(|d| d.message.contains("`test_only_reexport`")), "{diags:?}");
  assert!(diags.iter().any(|d| d.message.contains("`test_only_after_enum_glob`")), "{diags:?}");
}

#[test]
fn does_not_resurrect_dead_local_types_via_common_method_names_or_private_trait_imports() {
  let archive = r#"
-- crates/demo/Cargo.toml --
[package]
name = "demo"
version = "0.1.0"
edition = "2024"
-- crates/demo/src/lib.rs --
mod dead_types;

use std::fmt::Display;

pub fn entry(val: &dyn Display) -> String {
  let mut buf = Vec::<u8>::new();
  buf.push(1);
  format!("{val}:{}", buf.len())
}
-- crates/demo/src/dead_types.rs --
use std::fmt::{self, Display};

pub(crate) struct DeadFixture;

impl DeadFixture {
  pub(crate) fn new() -> Self {
    Self
  }
}

pub(crate) struct DeadErr;

impl Display for DeadErr {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("dead")
  }
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let cfg = TarskiConfig::default();

  let diags: Vec<_> = crate::check_vfs_raw(&vfs, &cfg)
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "rust-test-only-pub")
    .collect();
  assert_eq!(diags.len(), 2, "{diags:?}");
  assert!(diags.iter().any(|d| d.message.contains("`DeadFixture`")), "{diags:?}");
  assert!(diags.iter().any(|d| d.message.contains("`DeadErr`")), "{diags:?}");
}
