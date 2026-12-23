use super::{
  Stratum,
  TargetSpec,
  classify_stratum,
  glob_matches,
  line_number_at_offset,
  parse_config,
  strip_jsonc_comments,
};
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
fn txtar_parser_extracts_named_entries_and_ignores_preamble() {
  let archive = "\
comment preamble ignored
-- src/bad.rs --
fn broken() {}
-- src/empty.txt --
";
  let parsed = parse_txtar(archive);
  assert_eq!(parsed.get("src/bad.rs").map(String::as_str), Some("fn broken() {}\n"));
  assert_eq!(parsed.get("src/empty.txt").map(String::as_str), Some(""));
}

#[test]
fn parse_config_normalizes_manifest_paths_and_rejects_escapes() {
  let dotted_policy = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"./AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
project_manifest_path = \"./project.toml\"
waivers_path = \"./tarski_waivers.toml\"
";
  let parsed_config = parse_config(dotted_policy, None).expect("dotted manifest paths");
  assert_eq!(parsed_config.general.agents_md_path.as_str(), "AGENTS.md");
  assert_eq!(parsed_config.general.waivers_path.as_str(), "tarski_waivers.toml");
  assert_eq!(parsed_config.general.project_manifest_path.as_str(), "project.toml");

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
