use std::collections::{BTreeMap, BTreeSet};

use super::{
  Stratum,
  TargetSpec,
  classify_stratum,
  filter_and_check_baseline,
  glob_matches,
  line_number_at_offset,
  parse_baseline,
  parse_baseline_waiver_set,
  parse_config,
  strip_jsonc_comments,
};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::testing::txtar::parse_txtar;

#[test]
fn glob_and_target_derived_stratum_classification_respect_exclusions() {
  let targets = vec![
    TargetSpec {
      id: "tools".to_owned(),
      paths: vec!["tools/tarski/**".to_owned(), ".*".to_owned()],
      stratum: Stratum::S0,
      ..TargetSpec::default()
    },
    TargetSpec {
      exclude_paths: vec!["web-ui/tests/**".to_owned()],
      id: "ui".to_owned(),
      paths: vec!["crates/**".to_owned(), "web-ui/**".to_owned()],
      stratum: Stratum::S1,
      ..TargetSpec::default()
    },
    TargetSpec {
      id: "ui-smoke".to_owned(),
      paths: vec!["web-ui/tests/**".to_owned()],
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
  assert_eq!(
    classify_stratum(&targets, "web-ui/tests/bundle_smoke/main_test.ts"),
    Some(Stratum::S2)
  );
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
    RepoPath::new("src/a.rs"),
    BTreeSet::from(["rust-public-first".to_owned(), "unused-rule".to_owned()]),
  );
  baseline.insert(RepoPath::new("src/BadDir"), BTreeSet::from(["dir-naming".to_owned()]));
  let waivers_path = RepoPath::new("tarski_waivers.toml");
  let raw = vec![
    Diagnostic::error(&RepoPath::new("src/a.rs"), 10, "rust-public-first", "baselined"),
    Diagnostic::error(&RepoPath::new("src/b.rs"), 4, "rust-derive-sorted", "unbaselined"),
    Diagnostic::error(
      &RepoPath::new("src/BadDir/file.rs"),
      1,
      "dir-naming",
      "baselined via target",
    )
    .with_waiver_target(&RepoPath::new("src/BadDir/")),
  ];
  let active = filter_and_check_baseline(raw, &baseline, &waivers_path);
  assert_eq!(active.len(), 2, "{active:?}");
  assert_eq!(active[0].rule, "stale-baseline");
  assert_eq!(active[0].file.as_str(), "src/a.rs");
  assert_eq!(active[1].rule, "rust-derive-sorted");

  let toml_waivers = "\
[entries]
\"src/a.rs\" = [\"rust-public-first\", \"py-public-first\", \"prop-case-bound\"]
\"tools/b.py\" = [\"py-call-stepdown\", \"prop-case-bound\", \"file-budget\"]
";
  let parsed_base = parse_baseline(toml_waivers, &waivers_path).expect("toml waivers");
  assert_eq!(
    parsed_base,
    BTreeMap::from([
      (
        RepoPath::new("src/a.rs"),
        BTreeSet::from([
          "prop-case-bound".to_owned(),
          "py-public-first".to_owned(),
          "rust-public-first".to_owned()
        ])
      ),
      (
        RepoPath::new("tools/b.py"),
        BTreeSet::from([
          "file-budget".to_owned(),
          "prop-case-bound".to_owned(),
          "py-call-stepdown".to_owned()
        ])
      ),
    ])
  );
  let all = parse_baseline_waiver_set(toml_waivers, &waivers_path).expect("toml set");
  assert_eq!(all.len(), 6);
  assert!(all.contains(&(RepoPath::new("tools/b.py"), "py-call-stepdown".to_owned())));
  assert!(all.contains(&(RepoPath::new("tools/b.py"), "prop-case-bound".to_owned())));

  let bad_waivers = "[entries]\n\"../escape.rs\" = [\"comment-hygiene\"]\n";
  parse_baseline(bad_waivers, &waivers_path).unwrap_err();
  parse_baseline_waiver_set(bad_waivers, &waivers_path).unwrap_err();
}

#[test]
fn parse_config_normalizes_manifest_paths_and_rejects_escapes() {
  let dotted_policy = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"./AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"./tarski_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"./project.toml\"
";
  let parsed_cfg = parse_config(dotted_policy, None).expect("dotted manifest paths");
  assert_eq!(parsed_cfg.general.agents_md_path.as_str(), "AGENTS.md");
  assert_eq!(parsed_cfg.general.baseline_path.as_str(), "tarski_waivers.toml");
  assert_eq!(parsed_cfg.general.project_manifest_path.as_str(), "project.toml");

  let escaping_policy = dotted_policy.replace("./project.toml", "../outside.toml");
  parse_config(&escaping_policy, None).unwrap_err();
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
