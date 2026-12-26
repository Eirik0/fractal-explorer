use std::collections::BTreeSet;

use super::{
  GeneralConfig,
  ManifestConstantError,
  Stratum,
  TargetSpec,
  TarskiConfig,
  TopologyConfig,
  classify_stratum,
  collect_dir_stems,
  extract_binary_asset_extensions,
  format_manifest_constant_literal,
  glob_matches,
  line_number_at_offset,
  parse_config,
  resolve_manifest_dotted_key,
  strip_jsonc_comments,
};
use crate::diagnostics::RepoPath;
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

#[test]
fn resolve_manifest_dotted_key_walks_nested_tables_and_rejects_malformed_paths() {
  let parsed: toml::Value = toml::from_str(
    "top = \"ok\"\n[wasm]\ninitial_memory_bytes = 16777216\n[wasm.nested]\nflag = true\n",
  )
  .unwrap();
  assert_eq!(resolve_manifest_dotted_key(&parsed, "top").and_then(toml::Value::as_str), Some("ok"));
  assert_eq!(
    resolve_manifest_dotted_key(&parsed, "wasm.initial_memory_bytes")
      .and_then(toml::Value::as_integer),
    Some(16_777_216)
  );
  assert_eq!(
    resolve_manifest_dotted_key(&parsed, "wasm.nested.flag").and_then(toml::Value::as_bool),
    Some(true)
  );
  assert_eq!(resolve_manifest_dotted_key(&parsed, ""), None);
  assert_eq!(resolve_manifest_dotted_key(&parsed, ".wasm"), None);
  assert_eq!(resolve_manifest_dotted_key(&parsed, "wasm."), None);
  assert_eq!(resolve_manifest_dotted_key(&parsed, "wasm..initial_memory_bytes"), None);
  assert_eq!(resolve_manifest_dotted_key(&parsed, "wasm.missing"), None);
  assert_eq!(resolve_manifest_dotted_key(&parsed, "top.child"), None);
}

#[test]
fn format_manifest_constant_literal_validates_all_six_invariants() {
  let parsed: toml::Value = toml::from_str(
    r#"
[build]
enabled = true
label = "worker"
max_bytes = 2147483648
scale = 0.25
safe_max = 9007199254740991
safe_min = -9007199254740991
too_big = 9007199254740992
too_small = -9007199254740992
bad_float = nan
inf_float = inf
list = [1, 2]
"#,
  )
  .unwrap();
  let rust_constants = vec!["EXISTING".to_owned()];

  for (name, key, expected) in [
    ("BUILD_ENABLED", "build.enabled", "true"),
    ("BUILD_LABEL", "build.label", "\"worker\""),
    ("BUILD_SAFE_MAX", "build.safe_max", "9007199254740991"),
    ("BUILD_SAFE_MIN", "build.safe_min", "-9007199254740991"),
    ("BUILD_SCALE", "build.scale", "0.25"),
  ] {
    assert_eq!(
      format_manifest_constant_literal(name, key, &parsed, &rust_constants),
      Ok(expected.to_owned())
    );
  }

  for (name, key, expected, targets_name) in [
    ("lowerCase", "build.max_bytes", ManifestConstantError::InvalidName, true),
    ("9BAD", "build.max_bytes", ManifestConstantError::InvalidName, true),
    ("BAD-DASH", "build.max_bytes", ManifestConstantError::InvalidName, true),
    ("EXISTING", "build.max_bytes", ManifestConstantError::DuplicateConstant, true),
    ("MISSING", "build.nope", ManifestConstantError::MissingKey, false),
    (
      "TOO_BIG",
      "build.too_big",
      ManifestConstantError::UnsafeInteger { value: 9_007_199_254_740_992 },
      false,
    ),
    (
      "TOO_SMALL",
      "build.too_small",
      ManifestConstantError::UnsafeInteger { value: -9_007_199_254_740_992 },
      false,
    ),
    ("BAD_FLOAT", "build.bad_float", ManifestConstantError::NonFiniteFloat, false),
    ("INF_FLOAT", "build.inf_float", ManifestConstantError::NonFiniteFloat, false),
    ("LIST_VAL", "build.list", ManifestConstantError::UnsupportedKind, false),
    ("TABLE_VAL", "build", ManifestConstantError::UnsupportedKind, false),
  ] {
    let error = format_manifest_constant_literal(name, key, &parsed, &rust_constants).unwrap_err();
    assert_eq!(error, expected);
    assert_eq!(error.targets_name(), targets_name);
  }
}

#[test]
fn binary_asset_extensions_parse_match_case_insensitively_and_skip_dir_stems() {
  let default_policy = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"
";
  let default_config = parse_config(default_policy, None).unwrap();
  assert_eq!(default_config.general.binary_asset_extensions, Vec::<String>::new());

  let policy_with_assets = format!(
    "{default_policy}binary_asset_extensions = [\".ico\", \".PNG\", \"webp\", \"\", \".\"]\n"
  );
  let parsed = parse_config(&policy_with_assets, None).unwrap();
  assert_eq!(parsed.general.binary_asset_extensions, vec![".ico", ".PNG", "webp", "", "."]);
  let expected_normalized = BTreeSet::from(["ico".to_owned(), "png".to_owned(), "webp".to_owned()]);
  assert_eq!(parsed.general.normalized_binary_asset_extensions(), expected_normalized);
  assert_eq!(extract_binary_asset_extensions(&policy_with_assets), expected_normalized);
  assert_eq!(extract_binary_asset_extensions("[general\nbroken = "), BTreeSet::new());

  for matching in ["assets/hero.png", "assets/HERO.PNG", "assets/site.ico", "assets/tile.WEBP"] {
    assert!(
      parsed.general.is_binary_asset(&RepoPath::new(matching)),
      "expected binary asset match for {matching}"
    );
  }
  for non_matching in [
    "assets/.png",
    "assets/png",
    "assets/hero.png.txt",
    "assets/icon.svg",
    "assets/trailing.",
    "assets/code.rs",
  ] {
    assert!(
      !parsed.general.is_binary_asset(&RepoPath::new(non_matching)),
      "expected non-match for {non_matching}"
    );
  }

  let config = TarskiConfig {
    general: GeneralConfig {
      binary_asset_extensions: vec![".png".to_owned(), ".woff2".to_owned()],
      ..GeneralConfig::default()
    },
    topology: TopologyConfig {
      checked_dir_roots: BTreeSet::from([RepoPath::new("ui/src")]),
      ..TopologyConfig::default()
    },
    ..TarskiConfig::default()
  };
  let files = vec![
    RepoPath::new("ui/src/assets/a.png"),
    RepoPath::new("ui/src/assets/b.woff2"),
    RepoPath::new("ui/src/mixed/view.ts"),
    RepoPath::new("ui/src/mixed/thumb.png"),
  ];
  let stems = collect_dir_stems(&files, &config);
  assert!(!stems.contains_key("ui/src/assets"));
  assert_eq!(stems.get("ui/src/mixed"), Some(&BTreeSet::from(["view".to_owned()])));
}
