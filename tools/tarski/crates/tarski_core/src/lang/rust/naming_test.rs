use std::collections::BTreeMap;

use super::check_rust_naming;
use crate::config::{NamingConfig, ReplacementHints, TarskiConfig, tokenize_subwords};
use crate::diagnostics::RepoPath;

#[test]
fn checks_repo_owned_rust_items_bindings_aliases_and_proptest_blocks() {
  let source = r"
use external_crate::bad_buf;
use external_crate::other as local_buf;

pub struct BadCfg<'src, TVal> {
  pub msg_count: usize,
  marker: std::marker::PhantomData<&'src TVal>,
}

impl<'src, TVal> BadCfg<'src, TVal> {
  pub fn parse_err(&self, prev_val: usize) -> usize {
    let cur_pos = prev_val + self.msg_count;
    cur_pos
  }
}

macro_rules! bad_cfg_helper {
  () => {};
}

proptest! {
  #[test]
  fn prop_bad_buf(raw_buf in (0_u32..10).prop_map(|val_in| val_in)) {
    let err_out = raw_buf;
    prop_assert_eq!(err_out, raw_buf);
  }
}
";
  let parsed = syn::parse_file(source).unwrap();
  let config = sample_config();
  let path = RepoPath::new("crates/core/src/sample_test.rs");
  let mut diagnostics = Vec::new();
  check_rust_naming(&path, source, &parsed, &config, &mut diagnostics);

  let flagged: Vec<&str> = diagnostics
    .iter()
    .filter(|diagnostic| diagnostic.rule == "identifier-subword")
    .map(|diagnostic| {
      let span = diagnostic.span.expect("identifier span");
      &source[span.start()..span.end()]
    })
    .collect();
  assert_eq!(
    flagged,
    vec![
      "local_buf",
      "BadCfg",
      "src",
      "TVal",
      "msg_count",
      "src",
      "TVal",
      "parse_err",
      "prev_val",
      "prev_val",
      "cur_pos",
      "cur_pos",
      "bad_cfg_helper",
      "prop_bad_buf",
      "raw_buf",
      "val_in",
      "err_out",
    ]
  );
}

#[test]
fn exempts_trait_impl_item_names_extern_ffi_imports_and_member_accesses() {
  let source = r#"
use some_crate::{BufReader, ErrKind};

extern "C" {
  fn ffi_buf_init(raw_buf: *mut u8) -> i32;
}

impl ExternalTrait for CleanType {
  type Err = std::io::Error;
  const CFG_FLAG: u32 = 1;

  fn parse_buf(&self, input: &[u8]) -> Result<usize, Self::Err> {
    let _ = input.len();
    let count = self.attrs.len();
    let mapped = Result::<usize, usize>::Err(count).map_err(|error| error);
    Ok(mapped.unwrap_or(0))
  }
}
"#;
  let parsed = syn::parse_file(source).unwrap();
  let config = sample_config();
  let path = RepoPath::new("crates/core/src/clean.rs");
  let mut diagnostics = Vec::new();
  check_rust_naming(&path, source, &parsed, &config, &mut diagnostics);
  assert!(diagnostics.is_empty(), "external contracts must be exempt: {diagnostics:?}");
}

#[test]
fn checks_bindings_inside_trait_impl_bodies_while_exempting_trait_method_name() {
  let source = r"
impl ExternalTrait for CleanType {
  fn parse_buf(&self, raw_buf: usize) -> usize {
    let prev_val = raw_buf;
    prev_val
  }
}
";
  let parsed = syn::parse_file(source).unwrap();
  let config = sample_config();
  let path = RepoPath::new("crates/core/src/trait_body.rs");
  let mut diagnostics = Vec::new();
  check_rust_naming(&path, source, &parsed, &config, &mut diagnostics);

  let flagged: Vec<&str> = diagnostics
    .iter()
    .map(|diagnostic| {
      let span = diagnostic.span.expect("span");
      &source[span.start()..span.end()]
    })
    .collect();
  assert_eq!(flagged, vec!["raw_buf", "prev_val", "prev_val"]);
}

fn sample_config() -> TarskiConfig {
  TarskiConfig {
    naming: NamingConfig {
      allowed_compounds: ["cfg_attr", "cfg_test"].into_iter().map(tokenize_subwords).collect(),
      allowed_directories: std::collections::BTreeSet::new(),
      banned_subwords: BTreeMap::from([
        ("attr".to_owned(), ReplacementHints::new(vec!["attribute".to_owned()])),
        ("attrs".to_owned(), ReplacementHints::new(vec!["attributes".to_owned()])),
        ("buf".to_owned(), ReplacementHints::new(vec!["buffer".to_owned()])),
        ("cfg".to_owned(), ReplacementHints::new(vec!["config".to_owned()])),
        ("cur".to_owned(), ReplacementHints::new(vec!["current".to_owned()])),
        ("err".to_owned(), ReplacementHints::new(vec!["error".to_owned()])),
        ("msg".to_owned(), ReplacementHints::new(vec!["message".to_owned()])),
        ("pos".to_owned(), ReplacementHints::new(vec!["offset".to_owned(), "position".to_owned()])),
        ("prev".to_owned(), ReplacementHints::new(vec!["previous".to_owned()])),
        ("src".to_owned(), ReplacementHints::new(vec!["source".to_owned()])),
        ("val".to_owned(), ReplacementHints::new(vec!["value".to_owned()])),
      ]),
      scoped: Vec::new(),
    },
    ..TarskiConfig::default()
  }
}
