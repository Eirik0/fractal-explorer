use std::collections::BTreeSet;

use super::{CrateMountMap, RustFileTestKind, RustHygieneContext, check_rust_ast_hygiene};
use crate::config::{Stratum, TargetSpec, TarskiConfig};
use crate::diagnostics::RepoPath;
use crate::rules::has_cfg_test_attributes;

#[test]
fn evaluates_compound_cfg_test_predicates_and_flags_bare_tests_macros_and_fields() {
  let config_specimens = r#"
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
  let parsed = syn::parse_file(config_specimens).expect("parse");
  let results: Vec<bool> = parsed
    .items
    .iter()
    .map(|it| match it {
      syn::Item::Fn(f) => has_cfg_test_attributes(&f.attrs),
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
  let config = TarskiConfig {
    targets: vec![TargetSpec {
      id: "s1".to_owned(),
      paths: vec!["crates/**".to_owned()],
      stratum: Stratum::S1,
      ..TargetSpec::default()
    }],
    ..TarskiConfig::default()
  };
  let roots = BTreeSet::from(["crates/lib_a".to_owned()]);
  let context =
    RustHygieneContext { config: &config, crate_roots: &roots, test_kind: RustFileTestKind::Prod };
  let mut mounts = CrateMountMap::new();
  let mut diagnostics = Vec::new();
  let s1_parsed = syn::parse_file(s1_bad).expect("parse s1_bad");
  check_rust_ast_hygiene(
    &RepoPath::new("crates/lib_a/src/lib.rs"),
    &s1_parsed,
    &context,
    &mut mounts,
    &mut diagnostics,
  );

  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "rust-no-library-test-hooks").count(),
    3,
    "{diagnostics:?}"
  );
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "rust-no-inline-tests").count(),
    1,
    "{diagnostics:?}"
  );
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "rust-hermetic-test").count(),
    1,
    "{diagnostics:?}"
  );
}

#[test]
fn enforces_rust_bool_params_and_flat_named_fns() {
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
  assert!(cfg.fast && cfg.strict, "both modes active");
  assert!(verbose);
  let _closure = |x: u32| x + 1;
  private_helper(cfg.fast, cfg.strict);
}

fn private_helper(a: bool, b: bool) {
  let _ = (a, b);
}
"#;
  let config = TarskiConfig::default();
  let roots = BTreeSet::from(["crates/lib_a".to_owned()]);
  let context =
    RustHygieneContext { config: &config, crate_roots: &roots, test_kind: RustFileTestKind::Prod };
  let mut mounts = CrateMountMap::new();
  let mut valid_diagnostics = Vec::new();
  let valid_parsed = syn::parse_file(valid).expect("parse valid");
  check_rust_ast_hygiene(
    &RepoPath::new("crates/lib_a/src/lib.rs"),
    &valid_parsed,
    &context,
    &mut mounts,
    &mut valid_diagnostics,
  );
  assert!(valid_diagnostics.is_empty(), "{valid_diagnostics:?}");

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
  let mut bad_diagnostics = Vec::new();
  let bad_parsed = syn::parse_file(invalid).expect("parse invalid");
  check_rust_ast_hygiene(
    &RepoPath::new("crates/lib_a/src/bad.rs"),
    &bad_parsed,
    &context,
    &mut mounts,
    &mut bad_diagnostics,
  );
  assert_eq!(
    bad_diagnostics.iter().filter(|d| d.rule == "no-ambiguous-bool-params").count(),
    3,
    "{bad_diagnostics:?}"
  );
  assert_eq!(
    bad_diagnostics.iter().filter(|d| d.rule == "no-nested-named-fns").count(),
    1,
    "{bad_diagnostics:?}"
  );
  assert_eq!(bad_diagnostics.len(), 4, "{bad_diagnostics:?}");
}

#[test]
fn requires_cfg_test_when_production_modules_mount_testing_or_test_submodules() {
  let config = TarskiConfig::default();
  let roots = BTreeSet::from(["crates/lib_a".to_owned()]);
  let prod_context =
    RustHygieneContext { config: &config, crate_roots: &roots, test_kind: RustFileTestKind::Prod };

  let unguarded = r#"
mod testing;
mod parser_test;
#[path = "testing/fake_clock.rs"]
mod fake_clock;
#[cfg(test)]
mod guarded_testing;
#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
"#;
  let parsed = syn::parse_file(unguarded).expect("parse unguarded");
  let mut mounts = CrateMountMap::new();
  let mut diagnostics = Vec::new();
  check_rust_ast_hygiene(
    &RepoPath::new("crates/lib_a/src/lib.rs"),
    &parsed,
    &prod_context,
    &mut mounts,
    &mut diagnostics,
  );
  assert_eq!(
    diagnostics.iter().filter(|d| d.rule == "prod-test-exclusion").count(),
    3,
    "{diagnostics:?}"
  );

  let helper_context = RustHygieneContext {
    config: &config,
    crate_roots: &roots,
    test_kind: RustFileTestKind::TestHelper,
  };
  let router = syn::parse_file("pub(crate) mod txtar;\n").expect("parse router");
  let mut router_diagnostics = Vec::new();
  check_rust_ast_hygiene(
    &RepoPath::new("crates/lib_a/src/testing.rs"),
    &router,
    &helper_context,
    &mut CrateMountMap::new(),
    &mut router_diagnostics,
  );
  assert!(
    router_diagnostics.is_empty(),
    "testing.rs child mounts must pass: {router_diagnostics:?}"
  );

  let inner_config_file =
    syn::parse_file("#![cfg(test)]\nmod testing;\n").expect("parse inner cfg");
  let mut inner_diagnostics = Vec::new();
  check_rust_ast_hygiene(
    &RepoPath::new("crates/lib_a/src/harness.rs"),
    &inner_config_file,
    &prod_context,
    &mut CrateMountMap::new(),
    &mut inner_diagnostics,
  );
  assert!(
    inner_diagnostics.is_empty(),
    "#![cfg(test)] file mounts must pass: {inner_diagnostics:?}"
  );
}
