use super::check_rust_item_attributes;
use crate::diagnostics::RepoPath;
use crate::rules::text_fix::{LineIndex, SourceLineContext};

#[test]
fn accepts_must_use_drop_types_and_valid_target_feature_inline_contracts() {
  let valid = r#"
#[derive(Clone, Debug)]
#[must_use]
pub struct ScopeGuard;

impl Drop for ScopeGuard {
  fn drop(&mut self) {}
}

macro_rules! inner_body {
  ($x:expr) => {
    $x + 1.0
  };
}

#[inline(never)]
#[target_feature(enable = "avx2")]
pub(super) fn entry_vec(x: f64) -> f64 {
  #[must_use]
  struct LocalGuard;
  impl Drop for LocalGuard {
    fn drop(&mut self) {}
  }
  let _guard = LocalGuard;
  helper_vec(x)
}

#[inline]
#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2"))]
fn helper_vec(x: f64) -> f64 {
  inner_body!(x) * 2.0
}
"#;
  let parsed = syn::parse_file(valid).expect("parse valid");
  let lines = LineIndex::new(valid);
  let path = RepoPath::new("crates/demo/src/simd.rs");
  let context = SourceLineContext { path: &path, source: valid, lines: &lines };
  let mut diagnostics = Vec::new();
  check_rust_item_attributes(&context, &parsed, &mut diagnostics);
  assert_eq!(diagnostics, Vec::new());
}

#[test]
fn flags_missing_drop_must_use_and_target_feature_inline_violations() {
  let bad = r#"
pub struct MissingMustUseGuard;

impl Drop for MissingMustUseGuard {
  fn drop(&mut self) {}
}

impl Drop for ExternalTypeWithoutLocalStruct {
  fn drop(&mut self) {}
}

pub fn with_local_guard() {
  struct LocalMissingMustUse;
  impl Drop for LocalMissingMustUse {
    fn drop(&mut self) {}
  }
  let _g = LocalMissingMustUse;
}

macro_rules! define_bad_loop {
  ($name:ident) => {
    #[target_feature(enable = "avx2")]
    fn $name(x: f64) -> f64 {
      x
    }
  };
}

#[inline]
#[target_feature(enable = "avx2")]
pub(super) fn entry_with_inline(x: f64) -> f64 {
  x
}

#[inline(always)]
#[target_feature(enable = "avx2")]
fn helper_inline_always(x: f64) -> f64 {
  x
}

#[inline(never)]
#[target_feature(enable = "avx2")]
fn helper_inline_never(x: f64) -> f64 {
  x
}

#[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2"))]
fn helper_missing_inline(x: f64) -> f64 {
  x
}
"#;
  let parsed = syn::parse_file(bad).expect("parse bad");
  let lines = LineIndex::new(bad);
  let path = RepoPath::new("crates/demo/src/simd.rs");
  let context = SourceLineContext { path: &path, source: bad, lines: &lines };
  let mut diagnostics = Vec::new();
  check_rust_item_attributes(&context, &parsed, &mut diagnostics);
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "rust-drop-must-use").count(),
    3,
    "{diagnostics:?}"
  );
  assert!(
    diagnostics.iter().filter(|d| d.rule == "rust-drop-must-use").all(|d| d.edits.is_empty())
  );
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "rust-target-feature-inline").count(),
    5,
    "{diagnostics:?}"
  );
  assert!(
    diagnostics
      .iter()
      .filter(|d| d.rule == "rust-target-feature-inline")
      .all(|d| d.edits.is_empty())
  );
}
