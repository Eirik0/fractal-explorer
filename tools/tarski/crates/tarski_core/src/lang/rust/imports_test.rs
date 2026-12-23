use std::collections::BTreeSet;

use super::check_import_band_use_prefixes_and_tail_tests;
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};
use crate::rules::text_fix::{LineIndex, SourceLineContext};

fn run_imports(
  file_path: &str,
  source: &str,
  external_crates: Option<&BTreeSet<String>>,
) -> Vec<Diagnostic> {
  let parsed = syn::parse_file(source).expect("parse rust");
  let lines = LineIndex::new(source);
  let path = RepoPath::new(file_path);
  let context = SourceLineContext { path: &path, source, lines: &lines };
  let mut diagnostics = Vec::new();
  check_import_band_use_prefixes_and_tail_tests(
    &context,
    &parsed.attrs,
    &parsed.items,
    external_crates,
    &mut diagnostics,
  );
  diagnostics
}

#[test]
fn enforces_rust_mod_sorted_and_leaves_multiline_comments_or_interleaved_banners_diagnostic_only() {
  let valid_mods = r"
pub mod alpha;
pub mod beta;
pub(crate) mod crate_a;
mod priv_a;
mod priv_b;
";
  assert_eq!(run_imports("crates/demo/src/lib.rs", valid_mods, None), Vec::new());

  let bad_mods = "\
//! Crate doc stays anchored above modules.
// Zeta implementation note
mod zeta; // tail note
pub mod beta;
#[cfg(unix)]
pub mod alpha;
";
  let mod_diagnostics = run_imports("crates/demo/src/lib.rs", bad_mods, None);
  assert_eq!(mod_diagnostics.iter().filter(|d| d.rule == "rust-mod-sorted").count(), 2);
  let edits = select_non_overlapping_edits(
    bad_mods,
    &RepoPath::new("crates/demo/src/lib.rs"),
    &mod_diagnostics,
  );
  let fixed = apply_text_edits(bad_mods, &edits).unwrap();
  let expected = "\
//! Crate doc stays anchored above modules.
#[cfg(unix)]
pub mod alpha;
pub mod beta;
// Zeta implementation note
mod zeta; // tail note
";
  assert_eq!(fixed, expected);
  assert_eq!(run_imports("crates/demo/src/lib.rs", &fixed, None), Vec::new());

  let multiline_block = "\
mod zeta;
/* Multi-line block comment
   attached to alpha */
mod alpha;
";
  let block_diagnostics = run_imports("crates/demo/src/lib.rs", multiline_block, None);
  assert_eq!(block_diagnostics.len(), 1);
  assert!(
    block_diagnostics[0].edits.is_empty(),
    "multi-line block comment must stay diagnostic-only"
  );

  let interleaved_use_banner = "\
mod zeta;
use std::fmt;

// Topic banner after interleaved use

mod alpha;
";
  let external_crates = BTreeSet::from(["std".to_owned()]);
  let banner_diagnostics =
    run_imports("crates/demo/src/lib.rs", interleaved_use_banner, Some(&external_crates));
  assert_eq!(banner_diagnostics.len(), 1);
  assert!(
    banner_diagnostics[0].edits.is_empty(),
    "mid-band banner after interleaved use must stay diagnostic-only"
  );
}

#[test]
fn handles_banners_and_attached_comments_above_interleaved_use_items() {
  let external_crates = BTreeSet::from(["std".to_owned()]);
  let banner_before_use = "\
mod zeta;

// Topic banner before interleaved use

use std::fmt;
mod alpha;
";
  let before_use_diagnostics =
    run_imports("crates/demo/src/lib.rs", banner_before_use, Some(&external_crates));
  assert_eq!(before_use_diagnostics.len(), 1);
  assert!(
    before_use_diagnostics[0].edits.is_empty(),
    "mid-band banner before interleaved use must stay diagnostic-only"
  );

  let attached_use_comment = "\
mod zeta;

// Formatter import stays anchored on use
use std::fmt;
mod alpha;
";
  let attached_diagnostics =
    run_imports("crates/demo/src/lib.rs", attached_use_comment, Some(&external_crates));
  let attached_edits = select_non_overlapping_edits(
    attached_use_comment,
    &RepoPath::new("crates/demo/src/lib.rs"),
    &attached_diagnostics,
  );
  let attached_fixed = apply_text_edits(attached_use_comment, &attached_edits).unwrap();
  assert_eq!(
    attached_fixed,
    "mod alpha;\n\n// Formatter import stays anchored on use\nuse std::fmt;\nmod zeta;\n"
  );
}

#[test]
fn allows_contiguous_tail_cfg_test_mod_band_and_rejects_mid_file_test_mods() {
  let valid_tail = r#"
pub fn run() -> u32 {
  1
}

#[cfg(test)]
#[path = "engine_test/cases_a.rs"]
mod cases_a_tests;

#[cfg(test)]
#[path = "engine_test/cases_b.rs"]
mod cases_b_tests;
"#;
  assert_eq!(run_imports("crates/demo/src/engine.rs", valid_tail, None), Vec::new());

  let bad_mid = r#"
#[cfg(test)]
#[path = "engine_test/cases_a.rs"]
mod cases_a_tests;

pub fn run() -> u32 {
  1
}
"#;
  let bad_diagnostics = run_imports("crates/demo/src/engine.rs", bad_mid, None);
  assert!(bad_diagnostics.iter().any(|d| d.rule == "rust-tail-tests"), "{bad_diagnostics:?}");
}
