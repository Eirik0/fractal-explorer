use std::collections::BTreeSet;

use super::{CrateMountMap, RustHygieneContext, check_rust_ast_hygiene};
use crate::config::{RepoLintConfig, Stratum, TargetSpec};
use crate::rules::has_cfg_test_attrs;

#[test]
fn evaluates_compound_cfg_test_predicates_and_flags_bare_tests_macros_and_fields() {
  let cfg_specimens = r#"
#[cfg(test)]
fn direct() {}

#[cfg(all(not(unix), test))]
fn conjunctive() {}

#[cfg(any(test, all(test, unix)))]
fn disjunctive_all_test() {}

#[cfg(any(test, target_os = "windows"))]
fn cross_os_prod() {}

#[cfg(not(test))]
fn negated() {}
"#;
  let parsed = syn::parse_file(cfg_specimens).expect("parse");
  let results: Vec<bool> = parsed
    .items
    .iter()
    .map(|it| match it {
      syn::Item::Fn(f) => has_cfg_test_attrs(&f.attrs),
      _ => false,
    })
    .collect();
  assert_eq!(results, vec![true, true, true, false, false]);

  let s1_bad = r"
pub struct State {
  pub live: u32,
  #[cfg(test)]
  pub backdoor_field: u32,
}

pub enum Kind {
  Live,
  #[cfg(all(test, not(miri)))]
  TestOnly,
}

#[cfg(all(test, debug_assertions))]
macro_rules! test_only_macro {
  () => {};
}

#[tokio::test]
async fn bare_prod_test_with_sleep() {
  std::thread::sleep(std::time::Duration::from_millis(1));
}
";
  let cfg = RepoLintConfig {
    targets: vec![TargetSpec {
      id: "s1".to_owned(),
      paths: vec!["crates/**".to_owned()],
      stratum: Stratum::S1,
      ..TargetSpec::default()
    }],
    ..RepoLintConfig::default()
  };
  let roots = BTreeSet::from(["crates/lib_a".to_owned()]);
  let ctx = RustHygieneContext { cfg: &cfg, crate_roots: &roots };
  let mut mounts = CrateMountMap::new();
  let mut diags = Vec::new();
  let s1_parsed = syn::parse_file(s1_bad).expect("parse s1_bad");
  check_rust_ast_hygiene("crates/lib_a/src/lib.rs", &s1_parsed, &ctx, &mut mounts, &mut diags);

  assert_eq!(
    diags.iter().filter(|d| d.rule == "rust-no-library-test-hooks").count(),
    3,
    "{diags:?}"
  );
  assert_eq!(diags.iter().filter(|d| d.rule == "rust-no-inline-tests").count(), 1, "{diags:?}");
  assert_eq!(diags.iter().filter(|d| d.rule == "rust-hermetic-test").count(), 1, "{diags:?}");
}

#[test]
fn enforces_rust_bool_params_split_assert_and_flat_named_fns() {
  let valid = r#"
const _: () = {
  const fn assert_send_sync<T: Send + Sync>() {}
  fn witness() {
    assert_send_sync::<u32>();
  }
};

pub struct Config {
  pub fast: bool,
  pub strict: bool,
}

pub fn run(cfg: Config, verbose: bool) {
  assert!(cfg.fast || cfg.strict, "at least one mode");
  assert!(verbose);
  let _closure = |x: u32| x + 1;
  private_helper(cfg.fast, cfg.strict);
}

fn private_helper(a: bool, b: bool) {
  let _ = (a, b);
}
"#;
  let cfg = RepoLintConfig::default();
  let roots = BTreeSet::from(["crates/lib_a".to_owned()]);
  let ctx = RustHygieneContext { cfg: &cfg, crate_roots: &roots };
  let mut mounts = CrateMountMap::new();
  let mut valid_diags = Vec::new();
  let valid_parsed = syn::parse_file(valid).expect("parse valid");
  check_rust_ast_hygiene(
    "crates/lib_a/src/lib.rs",
    &valid_parsed,
    &ctx,
    &mut mounts,
    &mut valid_diags,
  );
  assert!(valid_diags.is_empty(), "{valid_diags:?}");

  let invalid = r#"
pub trait Gate {
  fn toggle(&mut self, render: bool, split: bool);
}

pub struct Runner;

impl Runner {
  pub(crate) fn configure(&self, fast: bool, strict: bool) {
    fn nested_helper() {}
    nested_helper();
    assert!(fast && strict, "both must hold");
  }
}

pub fn top_level(a: bool, b: bool) {
  assert!((a && b));
}
"#;
  let mut bad_diags = Vec::new();
  let bad_parsed = syn::parse_file(invalid).expect("parse invalid");
  check_rust_ast_hygiene("crates/lib_a/src/bad.rs", &bad_parsed, &ctx, &mut mounts, &mut bad_diags);
  assert_eq!(
    bad_diags.iter().filter(|d| d.rule == "no-ambiguous-bool-params").count(),
    3,
    "{bad_diags:?}"
  );
  assert_eq!(
    bad_diags.iter().filter(|d| d.rule == "no-nested-named-fns").count(),
    1,
    "{bad_diags:?}"
  );
  assert_eq!(
    bad_diags.iter().filter(|d| d.rule == "rust-split-assert").count(),
    2,
    "{bad_diags:?}"
  );
}
