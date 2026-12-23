use super::check_inner_doc_symbols;
use crate::diagnostics::RepoPath;

#[test]
fn validates_inner_doc_symbol_links_against_declarations_imports_and_prelude() {
  let source = r"
//! Covers [KnownType], [`aliased_helper()`], [Option], and [StaleType], ignoring [link](url).

use crate::dep::helper as aliased_helper;

pub struct KnownType;
";
  let parsed = syn::parse_file(source).expect("parse");
  let mut diagnostics = Vec::new();
  check_inner_doc_symbols(&RepoPath::new("crates/demo/src/lib.rs"), &parsed, &mut diagnostics);
  assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
  assert_eq!(diagnostics[0].rule, "rust-doc-symbol");
  assert!(diagnostics[0].message.contains("StaleType"));
}
