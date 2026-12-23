use std::collections::BTreeSet;

use super::check_rust_outline;
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::text_fix::{LineIndex, SourceLineContext};

fn run_outline(
  file_path: &str,
  source: &str,
  external_crates: Option<&BTreeSet<String>>,
) -> Vec<Diagnostic> {
  let parsed = syn::parse_file(source).expect("parse rust");
  let lines = LineIndex::new(source);
  let path = RepoPath::new(file_path);
  let context = SourceLineContext { path: &path, source, lines: &lines };
  let mut diagnostics = Vec::new();
  check_rust_outline(&context, &parsed, external_crates, &mut diagnostics);
  diagnostics
}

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
  let external_crates = BTreeSet::from(["std".to_owned()]);
  let diagnostics = run_outline("crates/demo/src/widget.rs", valid, Some(&external_crates));
  assert!(diagnostics.is_empty(), "unexpected diagnostics: {diagnostics:?}");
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
  let external_crates = BTreeSet::from(["std".to_owned()]);
  let diagnostics = run_outline("crates/demo/src/bad.rs", &bad_stepdown, Some(&external_crates));
  let rules: BTreeSet<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();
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
  let bad_constructor_stepdown = r"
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

  for bad_source in [bad_new_below_try_new, bad_order] {
    let diagnostics = run_outline("crates/demo/src/grid.rs", bad_source, None);
    assert!(diagnostics.iter().any(|d| d.rule == "rust-constructor-first"), "{diagnostics:?}");
  }

  let bad_stepdown_diagnostics =
    run_outline("crates/demo/src/grid.rs", bad_constructor_stepdown, None);
  assert!(
    bad_stepdown_diagnostics.iter().any(|d| d.rule == "rust-call-stepdown"),
    "{bad_stepdown_diagnostics:?}"
  );

  let valid_diagnostics = run_outline("crates/demo/src/grid.rs", valid_primary_new_first, None);
  assert!(
    valid_diagnostics.is_empty(),
    "expected valid constructor-first layout: {valid_diagnostics:?}"
  );
}
