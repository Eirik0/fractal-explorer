use std::collections::{BTreeMap, BTreeSet};

use super::{
  Stratum,
  TargetSpec,
  classify_stratum,
  filter_and_check_baseline,
  glob_matches,
  is_standalone_test_path,
  line_number_at_offset,
  parse_baseline,
  parse_baseline_waiver_set,
  strip_jsonc_comments,
};
use crate::diagnostics::Diagnostic;
use crate::test_support::parse_txtar;

#[test]
fn glob_and_target_derived_stratum_classification_respect_exclusions_and_standalone_tests() {
  let targets = vec![
    TargetSpec {
      id: "tools".to_owned(),
      paths: vec!["tools/repo_lint/**".to_owned(), ".*".to_owned()],
      stratum: Stratum::S0,
      ..TargetSpec::default()
    },
    TargetSpec {
      exclude_paths: vec!["web-ui/bundle*test.ts".to_owned()],
      id: "ui".to_owned(),
      paths: vec!["crates/**".to_owned(), "web-ui/**".to_owned()],
      stratum: Stratum::S1,
      ..TargetSpec::default()
    },
    TargetSpec {
      id: "ui-smoke".to_owned(),
      paths: vec!["web-ui/bundle*test.ts".to_owned()],
      standalone_tests: true,
      stratum: Stratum::S2,
      ..TargetSpec::default()
    },
    TargetSpec {
      id: "docs".to_owned(),
      paths: vec!["docs/**".to_owned()],
      stratum: Stratum::S2,
      ..TargetSpec::default()
    },
  ];
  assert!(glob_matches("crates/*/src/**/*.rs", "crates/app_core/src/lib.rs"));
  assert_eq!(classify_stratum(&targets, "web-ui/bundle.smoke.test.ts"), Some(Stratum::S2));
  assert!(is_standalone_test_path(&targets, "web-ui/bundle.smoke.test.ts"));
  assert!(!is_standalone_test_path(&targets, "web-ui/src/main.ts"));
  assert_eq!(classify_stratum(&targets, "web-ui/src/main.ts"), Some(Stratum::S1));
  assert_eq!(classify_stratum(&targets, ".oxlintrc.json"), Some(Stratum::S0));
}

#[test]
fn txtar_parser_and_baseline_filter_detect_stale_entries() {
  let archive = "\
comment preamble ignored
-- src/bad.rs --
fn broken() {}
-- src/empty.txt --
";
  let parsed = parse_txtar(archive);
  assert_eq!(parsed.get("src/bad.rs").map(String::as_str), Some("fn broken() {}\n"));
  assert_eq!(parsed.get("src/empty.txt").map(String::as_str), Some(""));

  let mut baseline = BTreeMap::new();
  baseline.insert(
    "src/a.rs".to_owned(),
    BTreeSet::from(["rust-public-first".to_owned(), "unused-rule".to_owned()]),
  );
  let raw = vec![
    Diagnostic::error("src/a.rs", 10, "rust-public-first", "baselined"),
    Diagnostic::error("src/b.rs", 4, "rust-derive-sorted", "unbaselined"),
  ];
  let active = filter_and_check_baseline(raw, &baseline, "repo_lint_waivers.toml");
  assert_eq!(active.len(), 2);
  assert_eq!(active[0].rule, "stale-baseline");
  assert_eq!(active[1].rule, "rust-derive-sorted");

  let toml_waivers = "\
[entries]
\"src/a.rs\" = [\"rust-public-first\", \"py-public-first\", \"prop-case-bound\"]
\"tools/b.py\" = [\"py-call-stepdown\", \"prop-case-bound\", \"file-budget\"]
";
  let parsed_base = parse_baseline(toml_waivers, "repo_lint_waivers.toml").expect("toml waivers");
  assert_eq!(
    parsed_base,
    BTreeMap::from([
      (
        "src/a.rs".to_owned(),
        BTreeSet::from([
          "prop-case-bound".to_owned(),
          "py-public-first".to_owned(),
          "rust-public-first".to_owned()
        ])
      ),
      (
        "tools/b.py".to_owned(),
        BTreeSet::from([
          "file-budget".to_owned(),
          "prop-case-bound".to_owned(),
          "py-call-stepdown".to_owned()
        ])
      ),
    ])
  );
  let all = parse_baseline_waiver_set(toml_waivers, "repo_lint_waivers.toml").expect("toml set");
  assert_eq!(all.len(), 6);
  assert!(all.contains(&("tools/b.py".to_owned(), "py-call-stepdown".to_owned())));
  assert!(all.contains(&("tools/b.py".to_owned(), "prop-case-bound".to_owned())));
}

#[test]
fn jsonc_stripper_and_offset_line_numbers_preserve_utf8_strings_and_strip_block_comments() {
  let jsonc = "{\n  /* multi-line\n     block comment */\n  // header\n  \"url\": \"https://a.test//b — /* keep */ \\\"—\\\"\", // comment\n  \"x\": 1\n}";
  let stripped = strip_jsonc_comments(jsonc);
  let parsed: serde_json::Value = serde_json::from_str(&stripped).expect("valid json after strip");
  assert_eq!(parsed["url"], "https://a.test//b — /* keep */ \"—\"");
  assert!(!stripped.contains("header"));
  assert!(!stripped.contains("block comment"));
  assert_eq!(line_number_at_offset("a\nb\nc", 3), 2);
}
