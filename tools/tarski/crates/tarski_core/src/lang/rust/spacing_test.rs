use super::check_rust_item_spacing;
use crate::diagnostics::{
  ByteSpan,
  Diagnostic,
  RepoPath,
  apply_text_edits,
  select_non_overlapping_edits,
};
use crate::rules::comments::scan_rust_comment_spans;
use crate::rules::text_fix::{LineIndex, SourceLineContext};

fn run_spacing(file_path: &str, source: &str) -> Vec<Diagnostic> {
  let parsed = syn::parse_file(source).expect("parse rust");
  let lines = LineIndex::new(source);
  let path = RepoPath::new(file_path);
  let context = SourceLineContext { path: &path, source, lines: &lines };
  let comments: Vec<ByteSpan> =
    scan_rust_comment_spans(source).into_iter().map(|c| c.span).collect();
  let mut diagnostics = Vec::new();
  check_rust_item_spacing(&context, &comments, &parsed, &mut diagnostics);
  diagnostics
}

#[test]
fn accepts_compact_use_mod_const_and_type_alias_groups() {
  let valid = r"
mod alpha;
mod beta;

use std::fmt;
use crate::demo::{
  First,
  Second,
};

const MIN_VAL: u32 = 1;
const MAX_VAL: u32 = 10;

type Id = u32;
type Count = usize;

pub struct Boxed;

impl Boxed {
  const TAG: u32 = 1;
  const MASK: u32 = 3;

  pub fn first() -> u32 {
    MIN_VAL + MAX_VAL + Self::TAG + Self::MASK
  }

  // Leading comment after a real blank line.
  pub fn second() -> usize {
    let _ = (fmt::Error, First, Second, 0 as Id);
    0 as Count
  }
}
";
  assert_eq!(run_spacing("crates/demo/src/spaced.rs", valid), Vec::new());
}

#[test]
fn emits_idempotent_blank_line_edits_preserving_leading_comments() {
  let missing = r"
pub fn alpha() -> u32 {
  1
}
pub fn beta() -> u32 {
  2
}

pub struct Holder;
impl Holder {
  pub fn one() {}
  // Comment without a blank line above it still lacks a blank separator.
  pub fn two() {}
}
";
  let bad_diagnostics = run_spacing("crates/demo/src/missing_gaps.rs", missing);
  let lines: Vec<usize> = bad_diagnostics.iter().map(|d| d.line).collect();
  assert_eq!(lines, vec![5, 10, 13]);

  let edits = select_non_overlapping_edits(
    missing,
    &RepoPath::new("crates/demo/src/missing_gaps.rs"),
    &bad_diagnostics,
  );
  let fixed = apply_text_edits(missing, &edits).unwrap();
  assert!(
    fixed.contains("  pub fn one() {}\n\n  // Comment without a blank line above it still lacks a blank separator.\n  pub fn two() {}"),
    "leading comment must stay attached to two():\n{fixed}"
  );
  assert_eq!(run_spacing("crates/demo/src/missing_gaps.rs", &fixed), Vec::new());
}
