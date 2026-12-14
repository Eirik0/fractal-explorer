use std::collections::BTreeSet;

use super::{CrateMountMap, RustHygieneContext, check_rust_hygiene, has_cfg_test_attrs};
use crate::config::{RepoLintConfig, Stratum, TargetSpec};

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
  check_rust_hygiene("crates/lib_a/src/lib.rs", s1_bad, &ctx, &mut mounts, &mut diags);

  assert_eq!(
    diags.iter().filter(|d| d.rule == "rust-no-library-test-hooks").count(),
    3,
    "{diags:?}"
  );
  assert_eq!(diags.iter().filter(|d| d.rule == "rust-no-inline-tests").count(), 1, "{diags:?}");
  assert_eq!(diags.iter().filter(|d| d.rule == "rust-hermetic-test").count(), 1, "{diags:?}");
}
