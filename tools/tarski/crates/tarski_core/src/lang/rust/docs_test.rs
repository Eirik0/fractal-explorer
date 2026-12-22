use super::check_inner_doc_symbols;
use crate::diagnostics::RepoPath;

#[test]
fn validates_inner_doc_symbol_links_against_declarations_imports_and_prelude() {
  let src = r"
//! Covers [KnownType], [`aliased_helper()`], [Option], and [StaleType], ignoring [link](url).

use crate::dep::helper as aliased_helper;

pub struct KnownType;
";
  let parsed = syn::parse_file(src).expect("parse");
  let mut diags = Vec::new();
  check_inner_doc_symbols(&RepoPath::new("crates/demo/src/lib.rs"), &parsed, &mut diags);
  assert_eq!(diags.len(), 1, "{diags:?}");
  assert_eq!(diags[0].rule, "rust-doc-symbol");
  assert!(diags[0].message.contains("StaleType"));
}
