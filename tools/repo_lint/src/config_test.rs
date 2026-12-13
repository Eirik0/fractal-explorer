use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::{
  Diagnostic,
  StrataConfig,
  Stratum,
  classify_stratum,
  filter_and_check_baseline,
  glob_matches,
  is_same_directory,
  line_number_at_offset,
  parse_txtar,
  strip_jsonc_comments,
};

#[test]
fn glob_and_stratum_classification_prioritize_s2_smoke_overrides() {
  let strata = StrataConfig {
    s0: vec!["tools/repo_lint/**".to_owned(), ".*".to_owned()],
    s1: vec!["crates/**".to_owned(), "web-ui/**".to_owned()],
    s2: vec!["docs/**".to_owned(), "web-ui/bundle.smoke.test.ts".to_owned()],
  };
  assert!(glob_matches("crates/*/src/**/*.rs", "crates/app_core/src/lib.rs"));
  assert_eq!(classify_stratum(&strata, "web-ui/bundle.smoke.test.ts"), Some(Stratum::S2));
  assert_eq!(classify_stratum(&strata, "web-ui/src/main.ts"), Some(Stratum::S1));
  assert_eq!(classify_stratum(&strata, ".oxlintrc.json"), Some(Stratum::S0));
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
  let active = filter_and_check_baseline(raw, &baseline, "repo_lint_baseline.json");
  assert_eq!(active.len(), 2);
  assert_eq!(active[0].rule, "stale-baseline");
  assert_eq!(active[1].rule, "rust-derive-sorted");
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

#[test]
fn canonical_directory_comparison_catches_dot_and_separator_aliases() {
  let base = std::env::temp_dir().join(format!("repo_lint_cwd_canon_{}", std::process::id()));
  let other = std::env::temp_dir().join(format!("repo_lint_other_canon_{}", std::process::id()));
  fs::create_dir_all(&base).expect("create base");
  fs::create_dir_all(&other).expect("create other");

  let canon = fs::canonicalize(&base).expect("canonicalize base");
  let dot_alias = base.join(".");
  assert!(is_same_directory(&dot_alias, Some(&base), Some(&canon)));
  assert!(!is_same_directory(&other, Some(&base), Some(&canon)));

  drop(fs::remove_dir_all(&base));
  drop(fs::remove_dir_all(&other));
}
