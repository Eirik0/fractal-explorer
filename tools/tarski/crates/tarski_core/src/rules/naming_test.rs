use std::collections::BTreeMap;

use super::{CompiledNamingPolicy, RULE_IDENTIFIER_SUBWORD};
use crate::config::{NamingConfig, ReplacementHints, ScopedNamingRule, tokenize_subwords};
use crate::diagnostics::{ByteSpan, RepoPath};

#[test]
fn tokenizes_snake_camel_pascal_acronyms_digits_and_atomic_dimensions() {
  assert_eq!(tokenize_subwords("WS_CLOSE_SUPERSEDED"), vec!["ws", "close", "superseded"]);
  assert_eq!(tokenize_subwords("HtmlAttrValue"), vec!["html", "attr", "value"]);
  assert_eq!(tokenize_subwords("HTTPServer"), vec!["http", "server"]);
  assert_eq!(tokenize_subwords("Canvas2D"), vec!["canvas", "2d"]);
  assert_eq!(tokenize_subwords("Canvas2DContext"), vec!["canvas", "2d", "context"]);
  assert_eq!(tokenize_subwords("render2dContext"), vec!["render", "2d", "context"]);
  assert_eq!(tokenize_subwords("2d_grid"), vec!["2d", "grid"]);
  assert_eq!(tokenize_subwords("buf2"), vec!["buf", "2"]);
  assert_eq!(tokenize_subwords("u32_val"), vec!["u", "32", "val"]);
  assert_eq!(tokenize_subwords("#buf"), vec!["buf"]);
  assert_eq!(tokenize_subwords("r#err"), vec!["err"]);
  assert_eq!(tokenize_subwords("'src"), vec!["src"]);
  assert_eq!(tokenize_subwords("_prev_val_"), vec!["prev", "val"]);
  assert_eq!(tokenize_subwords("i"), Vec::<String>::new());
  assert_eq!(tokenize_subwords("_x"), Vec::<String>::new());
  assert_eq!(tokenize_subwords("'a"), Vec::<String>::new());
  assert_eq!(tokenize_subwords("_"), Vec::<String>::new());
}

#[test]
fn masks_allowed_compounds_without_hiding_adjacent_banned_subwords() {
  let naming = sample_naming_config();
  let path = RepoPath::new("tools/check.rs");
  let policy = CompiledNamingPolicy::for_path(&naming, &path).unwrap();
  let mut diagnostics = Vec::new();

  for allowed in ["cfg_attr", "cfg_meta", "has_cfg_test_attributes", "tmp_path", "isCfgTest"] {
    policy.check_identifier(1, None, allowed, &mut diagnostics);
  }
  assert!(diagnostics.is_empty(), "allowed compounds must pass: {diagnostics:?}");

  policy.check_identifier(3, Some(ByteSpan::new(4, 16)), "tmp_path_buf", &mut diagnostics);
  assert_eq!(diagnostics.len(), 1);
  assert_eq!(diagnostics[0].rule, RULE_IDENTIFIER_SUBWORD);
  assert_eq!(diagnostics[0].span, Some(ByteSpan::new(4, 16)));
  assert_eq!(diagnostics[0].message, "Subword 'buf' in 'tmp_path_buf' is banned; use 'buffer'.");
}

#[test]
fn formats_single_and_multi_choice_hints_and_overlays_scoped_rules_monotonically() {
  let naming = sample_naming_config();
  let root_path = RepoPath::new("crates/app_server/src/main.rs");
  let math_path = RepoPath::new("crates/app_core/src/light.rs");
  let excluded_path = RepoPath::new("crates/app_core/build.config.ts");

  let root_policy = CompiledNamingPolicy::for_path(&naming, &root_path).unwrap();
  let math_policy = CompiledNamingPolicy::for_path(&naming, &math_path).unwrap();
  let excluded_policy = CompiledNamingPolicy::for_path(&naming, &excluded_path).unwrap();

  let mut root_diagnostics = Vec::new();
  root_policy.check_identifier(1, None, "root_dir", &mut root_diagnostics);
  assert!(root_diagnostics.is_empty(), "dir stays allowed at root");

  root_policy.check_identifier(2, None, "diag_list", &mut root_diagnostics);
  root_policy.check_identifier(3, None, "ws_client", &mut root_diagnostics);
  assert_eq!(
    root_diagnostics[0].message,
    "Subword 'diag' in 'diag_list' is banned; use 'diagonal' or 'diagnostic'."
  );
  assert_eq!(
    root_diagnostics[1].message,
    "Subword 'ws' in 'ws_client' is banned; use 'websocket', 'whitespace', or 'workspace'."
  );

  let mut math_diagnostics = Vec::new();
  math_policy.check_identifier(4, None, "light_dir", &mut math_diagnostics);
  math_policy.check_identifier(5, None, "pixel_buf", &mut math_diagnostics);
  assert_eq!(math_diagnostics.len(), 2);
  assert_eq!(
    math_diagnostics[0].message,
    "Subword 'dir' in 'light_dir' is banned; use 'direction'."
  );
  assert_eq!(math_diagnostics[1].message, "Subword 'buf' in 'pixel_buf' is banned; use 'buffer'.");

  let mut excluded_diagnostics = Vec::new();
  excluded_policy.check_identifier(1, None, "out_dir", &mut excluded_diagnostics);
  assert!(excluded_diagnostics.is_empty(), "exclude_paths must skip scoped dir ban");
}

fn sample_naming_config() -> NamingConfig {
  NamingConfig {
    allowed_compounds: ["cfg_attr", "cfg_meta", "cfg_test", "tmp_path"]
      .into_iter()
      .map(tokenize_subwords)
      .collect(),
    allowed_directories: std::collections::BTreeSet::new(),
    banned_subwords: BTreeMap::from([
      ("buf".to_owned(), ReplacementHints::new(vec!["buffer".to_owned()])),
      ("cfg".to_owned(), ReplacementHints::new(vec!["config".to_owned()])),
      (
        "diag".to_owned(),
        ReplacementHints::new(vec!["diagonal".to_owned(), "diagnostic".to_owned()]),
      ),
      ("tmp".to_owned(), ReplacementHints::new(vec!["temp".to_owned()])),
      (
        "ws".to_owned(),
        ReplacementHints::new(vec![
          "websocket".to_owned(),
          "whitespace".to_owned(),
          "workspace".to_owned(),
        ]),
      ),
    ]),
    scoped: vec![ScopedNamingRule {
      banned_subwords: BTreeMap::from([(
        "dir".to_owned(),
        ReplacementHints::new(vec!["direction".to_owned()]),
      )]),
      exclude_paths: vec!["**/build.config.ts".to_owned()],
      paths: vec!["crates/app_core/**".to_owned()],
    }],
  }
}
