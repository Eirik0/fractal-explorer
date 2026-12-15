use std::collections::BTreeSet;

use super::check_rust_outline;

#[test]
fn accepts_valid_three_tier_public_first_same_receiver_stepdown_and_derives() {
  let valid = r#"
//! Verifies [Widget], [`entry`], [Drop], [Vec], [super::ParentItem], [make_tag], and `#[derive]`.

use std::collections::BTreeSet;
use crate::other::Helper;

macro_rules! make_tag {
  () => { 1_u32 };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Widget {
  count: u32,
}

impl Widget {
  pub fn build() -> Self {
    let mut w = Self { count: 0 };
    w.prepare();
    w
  }

  pub(crate) fn internal_count(&self) -> u32 {
    self.count + Helper::offset() + u32::try_from(BTreeSet::<u8>::new().len()).unwrap_or(0)
  }

  pub(crate) fn internal_slice(&self) -> Self {
    Self::build()
  }

  pub(crate) fn status_code() -> u32 {
    200
  }

  fn prepare(&mut self) {
    self.reset_to_default();
  }

  fn reset_to_default(&mut self) {
    let _ = Self::build;
    self.count = make_tag!();
  }

  #[cfg(test)]
  fn fixture() -> Self {
    Self::build()
  }
}

#[cfg(test)]
impl Widget {
  fn helper_before_pub() -> u32 {
    1
  }

  pub fn test_only_builder() -> u32 {
    Self::helper_before_pub()
  }
}

pub fn entry() -> u32 {
  crate_step()
}

pub(crate) fn crate_step() -> u32 {
  even(2)
}

fn even(n: u32) -> u32 {
  if n == 0 { 0 } else { odd(n - 1) }
}

fn odd(n: u32) -> u32 {
  even(n - 1)
}

#[cfg(test)]
#[path = "widget_test.rs"]
mod tests;
"#;
  let ext = BTreeSet::from(["std".to_owned()]);
  let parsed = syn::parse_file(valid).expect("parse valid rust");
  let mut diags = Vec::new();
  check_rust_outline("crates/demo/src/widget.rs", &parsed, Some(&ext), &mut diags);
  assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
}

#[test]
fn flags_unsorted_derives_bare_use_tier_inversions_stepdown_and_stale_doc_links() {
  let bad = r#"
//! Mentions [MissingSymbol].

use child_mod::Thing;

#[derive(Debug, Clone)]
pub struct Bad;

#[cfg(test)]
#[path = "bad_test.rs"]
mod tests;

use std::fmt;

fn helper_first() -> u32 {
  helper_second()
}

pub fn late_public() -> u32 {
  let _ = fmt::Error;
  helper_first() + Thing::val()
}

fn helper_second() -> u32 {
  1
}
"#;
  let mut bad_stepdown = String::from(bad);
  bad_stepdown.push_str("\nfn caller_below() -> u32 { helper_second() }\n");
  let ext = BTreeSet::from(["std".to_owned()]);
  let parsed = syn::parse_file(&bad_stepdown).expect("parse bad rust");
  let mut diags = Vec::new();
  check_rust_outline("crates/demo/src/bad.rs", &parsed, Some(&ext), &mut diags);
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("rust-doc-symbol"));
  assert!(rules.contains("rust-use-prefix"));
  assert!(rules.contains("rust-derive-sorted"));
  assert!(rules.contains("rust-tail-tests"));
  assert!(rules.contains("rust-import-band"));
  assert!(rules.contains("rust-public-first"));
  assert!(rules.contains("rust-call-stepdown"));
}

#[test]
fn enforces_primary_new_and_constructor_stepdown() {
  let valid_primary_new_first = r"
pub struct Grid(u32);

impl Grid {
  pub(crate) fn new(v: u32) -> Self {
    Self(v)
  }

  pub(crate) fn from_pair(a: u32, b: u32) -> Option<Self> {
    Self::try_new(a + b)
  }

  pub(crate) fn try_new(v: u32) -> Option<Self> {
    (v > 0).then(|| Self::new(v))
  }

  pub(crate) fn slice(&self) -> Self {
    Self::new(self.0)
  }
}
";
  let bad_new_below_try_new = r"
pub struct Grid(u32);

impl Grid {
  pub(crate) fn try_new(v: u32) -> Option<Self> {
    (v > 0).then(|| Self::new(v))
  }

  pub(crate) fn new(v: u32) -> Self {
    Self(v)
  }
}
";
  let bad_order = r"
pub struct Grid(u32);

impl Grid {
  pub(crate) fn slice(&self) -> Self {
    Self::new(self.0)
  }

  pub(crate) fn new(v: u32) -> Self {
    Self(v)
  }
}
";
  let bad_ctor_stepdown = r"
pub struct Grid(u32);

impl Grid {
  pub(crate) fn new(v: u32) -> Self {
    Self(v)
  }

  pub(crate) fn try_new(v: u32) -> Option<Self> {
    (v > 0).then(|| Self::new(v))
  }

  pub(crate) fn from_pair(a: u32, b: u32) -> Option<Self> {
    Self::try_new(a + b)
  }
}
";

  for bad_src in [bad_new_below_try_new, bad_order] {
    let mut diags = Vec::new();
    check_rust_outline(
      "crates/demo/src/grid.rs",
      &syn::parse_file(bad_src).expect("parse"),
      None,
      &mut diags,
    );
    assert!(diags.iter().any(|d| d.rule == "rust-constructor-first"), "{diags:?}");
  }

  let mut diags_bad_step = Vec::new();
  check_rust_outline(
    "crates/demo/src/grid.rs",
    &syn::parse_file(bad_ctor_stepdown).expect("parse"),
    None,
    &mut diags_bad_step,
  );
  assert!(diags_bad_step.iter().any(|d| d.rule == "rust-call-stepdown"), "{diags_bad_step:?}");

  let mut diags_ok = Vec::new();
  check_rust_outline(
    "crates/demo/src/grid.rs",
    &syn::parse_file(valid_primary_new_first).expect("parse"),
    None,
    &mut diags_ok,
  );
  assert!(diags_ok.is_empty(), "expected valid constructor-first layout: {diags_ok:?}");
}

#[test]
fn enforces_rust_mod_sorted_across_visibility_tiers_and_alphabetical_names() {
  let valid_mods = r"
pub mod alpha;
pub mod beta;
pub(crate) mod crate_a;
mod priv_a;
mod priv_b;
";
  let mut ok_diags = Vec::new();
  check_rust_outline(
    "crates/demo/src/lib.rs",
    &syn::parse_file(valid_mods).expect("parse"),
    None,
    &mut ok_diags,
  );
  assert!(ok_diags.is_empty(), "{ok_diags:?}");

  let bad_mods = r"
mod zeta;
pub mod beta;
pub mod alpha;
";
  let mut diags_mods = Vec::new();
  check_rust_outline(
    "crates/demo/src/lib.rs",
    &syn::parse_file(bad_mods).expect("parse"),
    None,
    &mut diags_mods,
  );
  assert_eq!(
    diags_mods.iter().filter(|d| d.rule == "rust-mod-sorted").count(),
    2,
    "{diags_mods:?}"
  );
}

#[test]
fn allows_contiguous_tail_cfg_test_mod_band_and_rejects_mid_file_test_mods() {
  let valid_tail = r#"
pub fn run() -> u32 {
  1
}

#[cfg(test)]
#[path = "engine_test/cases_a.rs"]
mod cases_a_tests;

#[cfg(test)]
#[path = "engine_test/cases_b.rs"]
mod cases_b_tests;
"#;
  let mut ok_diags = Vec::new();
  check_rust_outline(
    "crates/demo/src/engine.rs",
    &syn::parse_file(valid_tail).expect("parse"),
    None,
    &mut ok_diags,
  );
  assert!(ok_diags.is_empty(), "contiguous tail #[cfg(test)] mods must pass: {ok_diags:?}");

  let bad_mid = r#"
#[cfg(test)]
#[path = "engine_test/cases_a.rs"]
mod cases_a_tests;

pub fn run() -> u32 {
  1
}
"#;
  let mut bad_diags = Vec::new();
  check_rust_outline(
    "crates/demo/src/engine.rs",
    &syn::parse_file(bad_mid).expect("parse"),
    None,
    &mut bad_diags,
  );
  assert!(bad_diags.iter().any(|d| d.rule == "rust-tail-tests"), "{bad_diags:?}");
}
