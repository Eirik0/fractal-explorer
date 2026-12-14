use super::check_rust_item_spacing;

#[test]
fn enforces_blank_lines_between_rust_items_while_allowing_compact_use_and_const_groups() {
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
  let parsed_valid = syn::parse_file(valid).expect("parse valid rust");
  let mut ok_diags = Vec::new();
  check_rust_item_spacing("crates/demo/src/spaced.rs", valid, &parsed_valid, &mut ok_diags);
  assert!(ok_diags.is_empty(), "unexpected item-spacing diagnostics: {ok_diags:?}");

  let missing_blank_lines = r"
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
  let parsed_missing = syn::parse_file(missing_blank_lines).expect("parse missing-gap rust");
  let mut bad_diags = Vec::new();
  check_rust_item_spacing(
    "crates/demo/src/missing_gaps.rs",
    missing_blank_lines,
    &parsed_missing,
    &mut bad_diags,
  );
  let lines: Vec<usize> =
    bad_diags.iter().filter(|d| d.rule == "rust-item-spacing").map(|d| d.line).collect();
  assert_eq!(lines, vec![5, 10, 13]);
}
