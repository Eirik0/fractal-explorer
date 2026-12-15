use std::fs;

use super::check_property_test_hygiene;
use crate::config::parse_txtar;

const VALID_PROP_ARCHIVE: &str = r#"
-- crates/core/src/math_test.rs --
use proptest::prelude::*;

#[test]
fn point_edge_case() {
  assert_eq!(1 + 1, 2);
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(32))]

  #[test]
  fn prop_commutative(a in 0_u32..100, b in 0_u32..100) {
    prop_assert_eq!(a + b, b + a);
  }
}
-- crates/engine/tests/it/deep_oracles.rs --
use proptest::prelude::*;

proptest! {
  #![proptest_config(ProptestConfig::with_cases(512))]

  #[test]
  fn deep_release_sweep(x in 0_u32..1000) {
    prop_assert!(x < 1000);
  }
}
-- ui/src/math_test.ts --
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import * as fc from "fast-check";

void describe("math", () => {
  void it("handles zero", () => {
    assert.equal(0, 0);
  });

  void it("preserves identity", () => {
    fc.assert(
      fc.property(fc.integer(), n => {
        assert.equal(n, n);
      }),
      { numRuns: 100 },
    );
  });
});
"#;

const INVALID_PROP_ARCHIVE: &str = r#"
-- crates/core/proptest-regressions/math.proptest-regressions --
cc 0123456789abcdef
-- crates/core/src/bad_test.rs --
use proptest::prelude::*;

proptest! {
  #[test]
  fn prop_unbounded(a in 0_u32..10) {
    prop_assert!(a < 10);
  }
}

#[test]
fn trailing_unit_test() {
  assert_eq!(2, 2);
}
-- ui/src/bad_test.ts --
import { describe, it } from "node:test";
import * as fc from "fast-check";

void describe("bad", () => {
  void it("unbounded property", () => {
    fc.assert(fc.property(fc.integer(), () => true));
  });

  void it("excessive property", () => {
    fc.assert(fc.property(fc.integer(), () => true), { numRuns: 500 });
  });

  void it("trailing unit", () => {
    // deterministic test after fast-check property test
  });
});

void describe("second suite after property suite", () => {
  void it("cross-describe trailing unit", () => {
    // deterministic test in later describe block after earlier property describe block
  });
});
"#;

#[test]
fn enforces_property_case_bounds_tail_bands_and_regression_file_bans() {
  let ok_diags = run_prop_archive("ok", VALID_PROP_ARCHIVE);
  assert!(ok_diags.is_empty(), "expected clean property suites: {ok_diags:?}");

  let bad_diags = run_prop_archive("bad", INVALID_PROP_ARCHIVE);
  let rules: Vec<&str> = bad_diags.iter().map(|d| d.rule.as_str()).collect();
  assert_eq!(
    rules,
    vec![
      "proptest-regressions",
      "prop-case-bound",
      "test-prop-tail-band",
      "prop-case-bound",
      "prop-case-bound",
      "test-prop-tail-band",
      "test-prop-tail-band",
    ],
    "{bad_diags:?}"
  );
}

fn run_prop_archive(tag: &str, archive: &str) -> Vec<crate::config::Diagnostic> {
  let temp = std::env::temp_dir().join(format!("repo_lint_props_{tag}_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  let files = parse_txtar(archive);
  for (rel, body) in &files {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }
  let paths: Vec<String> = files.keys().cloned().collect();
  let mut diags = Vec::new();
  check_property_test_hygiene(&temp, &paths, &mut diags).expect("prop check");
  drop(fs::remove_dir_all(&temp));
  diags
}
