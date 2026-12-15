use super::check_rust_item_attributes;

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
  let mut diags = Vec::new();
  check_rust_item_attributes("crates/demo/src/simd.rs", &parsed, &mut diags);
  assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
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
  let mut diags = Vec::new();
  check_rust_item_attributes("crates/demo/src/simd.rs", &parsed, &mut diags);
  assert_eq!(diags.iter().filter(|d| d.rule == "rust-drop-must-use").count(), 3, "{diags:?}");
  assert_eq!(
    diags.iter().filter(|d| d.rule == "rust-target-feature-inline").count(),
    5,
    "{diags:?}"
  );
}

#[test]
fn enforces_canonical_outer_attribute_order_and_cfg_attr_rank_inheritance() {
  let valid = r#"
/// Documented repr-C configuration record.
#[cfg(unix)]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
#[must_use]
pub struct Packet {
  pub len: u32,
}

impl Packet {
  /// Returns packet byte length.
  #[must_use]
  #[inline]
  #[cfg_attr(target_arch = "x86_64", expect(clippy::inline_always, reason = "ok"))]
  pub const fn byte_len(self) -> u32 {
    self.len
  }
}
"#;
  let valid_parsed = syn::parse_file(valid).expect("parse valid attrs");
  let mut valid_diags = Vec::new();
  check_rust_item_attributes("crates/demo/src/packet.rs", &valid_parsed, &mut valid_diags);
  assert!(valid_diags.is_empty(), "unexpected attr-order diagnostics: {valid_diags:?}");

  let bad = r#"
#[must_use]
#[derive(Clone, Debug)]
#[repr(C)]
/// Late doc comment after attributes.
pub struct Inverted(pub u32);

impl Inverted {
  #[inline]
  #[must_use]
  pub const fn first(self) -> u32 {
    self.0
  }

  #[cfg_attr(unix, expect(dead_code, reason = "demo"))]
  #[must_use]
  pub const fn second(self) -> u32 {
    self.0
  }
}
"#;
  let bad_parsed = syn::parse_file(bad).expect("parse bad attrs");
  let mut bad_diags = Vec::new();
  check_rust_item_attributes("crates/demo/src/packet.rs", &bad_parsed, &mut bad_diags);
  assert_eq!(bad_diags.iter().filter(|d| d.rule == "rust-attr-order").count(), 5, "{bad_diags:?}");
}
