use std::collections::BTreeMap;

use super::super::syntax::parse_python_315;
use super::check_python_naming;
use crate::config::{NamingConfig, ReplacementHints, TarskiConfig, tokenize_subwords};
use crate::diagnostics::RepoPath;

#[test]
fn checks_python_definitions_params_bindings_type_aliases_and_aliased_imports() {
  let source = "\
import external_buf
from external_pkg import raw_cfg as local_cfg

type MsgAlias[TVal] = list[TVal]

class BadCfg:
  msg_count: int = 0

  def __init__(self, prev_val: int, /, *arg_buf: int, cur_pos: int = 0, **opt_map: int) -> None:
    self.attr = prev_val + cur_pos + len(arg_buf) + len(opt_map)

def parse_err(tmp_path: str, src_val: int) -> int:
  buf_list = [el_item for el_item in [src_val] if (val_hit := el_item) > 0]
  try:
    with open(tmp_path) as raw_buf:
      for cur_item in buf_list:
        return cur_item + len(raw_buf.read()) + len(local_cfg) + len(external_buf)
  except OSError as err:
    return len(str(err))
  return 0
";
  let parsed = parse_python_315(source);
  let path = RepoPath::new("tools/check_test.py");
  let mut diagnostics = Vec::new();
  check_python_naming(&path, source, &parsed.syntax().body, &sample_config(), &mut diagnostics);

  let flagged: Vec<&str> = diagnostics
    .iter()
    .filter(|diagnostic| diagnostic.rule == "identifier-subword")
    .map(|diagnostic| {
      let span = diagnostic.span.expect("span");
      &source[span.start()..span.end()]
    })
    .collect();
  assert_eq!(
    flagged,
    vec![
      "local_cfg",
      "MsgAlias",
      "TVal",
      "BadCfg",
      "msg_count",
      "prev_val",
      "prev_val",
      "cur_pos",
      "cur_pos",
      "arg_buf",
      "opt_map",
      "parse_err",
      "src_val",
      "src_val",
      "buf_list",
      "el_item",
      "val_hit",
      "raw_buf",
      "cur_item",
      "err",
    ]
  );
}

#[test]
fn exempts_dunders_raw_imports_and_attribute_accesses() {
  let source = "\
import raw_buf
from external_mod import raw_cfg

class CleanWrapper:
  def __repr__(self) -> str:
    self.err = raw_buf.cfg
    return str(self.msg) + str(raw_cfg.val)
";
  let parsed = parse_python_315(source);
  let path = RepoPath::new("tools/clean.py");
  let mut diagnostics = Vec::new();
  check_python_naming(&path, source, &parsed.syntax().body, &sample_config(), &mut diagnostics);
  assert!(diagnostics.is_empty(), "dunders/raw imports/attributes must pass: {diagnostics:?}");
}

fn sample_config() -> TarskiConfig {
  TarskiConfig {
    naming: NamingConfig {
      allowed_compounds: vec![tokenize_subwords("tmp_path")],
      allowed_directories: std::collections::BTreeSet::new(),
      banned_subwords: BTreeMap::from([
        ("attr".to_owned(), ReplacementHints::new(vec!["attribute".to_owned()])),
        ("buf".to_owned(), ReplacementHints::new(vec!["buffer".to_owned()])),
        ("cfg".to_owned(), ReplacementHints::new(vec!["config".to_owned()])),
        ("cur".to_owned(), ReplacementHints::new(vec!["current".to_owned()])),
        ("el".to_owned(), ReplacementHints::new(vec!["element".to_owned()])),
        ("err".to_owned(), ReplacementHints::new(vec!["error".to_owned()])),
        ("msg".to_owned(), ReplacementHints::new(vec!["message".to_owned()])),
        ("opt".to_owned(), ReplacementHints::new(vec!["option".to_owned(), "options".to_owned()])),
        ("pos".to_owned(), ReplacementHints::new(vec!["offset".to_owned(), "position".to_owned()])),
        ("prev".to_owned(), ReplacementHints::new(vec!["previous".to_owned()])),
        ("src".to_owned(), ReplacementHints::new(vec!["source".to_owned()])),
        ("tmp".to_owned(), ReplacementHints::new(vec!["temp".to_owned()])),
        ("val".to_owned(), ReplacementHints::new(vec!["value".to_owned()])),
      ]),
      scoped: Vec::new(),
    },
    ..TarskiConfig::default()
  }
}
