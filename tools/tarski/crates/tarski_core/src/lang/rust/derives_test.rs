use super::check_rust_derives;
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};
use crate::rules::text_fix::{LineIndex, SourceLineCtx};

fn run_derives(src: &str) -> Vec<Diagnostic> {
  let parsed = syn::parse_file(src).expect("parse rust");
  let lines = LineIndex::new(src);
  let path = RepoPath::new("crates/demo/src/packet.rs");
  let ctx = SourceLineCtx { rel: &path, source: src, lines: &lines };
  let mut diags = Vec::new();
  check_rust_derives(&ctx, &parsed, &mut diags);
  diags
}

#[test]
fn sorts_single_and_multiline_derives_and_bails_on_multiline_block_comments() {
  let multiline_derive = "\
#[derive(
  // Needed for wire output
  serde::Serialize,
  Clone, // cheap copy
  Debug
)]
pub struct WireMsg;
";
  let diags = run_derives(multiline_derive);
  assert_eq!(diags.len(), 1);
  let edits = select_non_overlapping_edits(
    multiline_derive,
    &RepoPath::new("crates/demo/src/packet.rs"),
    &diags,
  );
  let fixed = apply_text_edits(multiline_derive, &edits).unwrap();
  let expected = "\
#[derive(
  Clone, // cheap copy
  Debug,
  // Needed for wire output
  serde::Serialize
)]
pub struct WireMsg;
";
  assert_eq!(fixed, expected);
  assert_eq!(run_derives(&fixed), Vec::new());

  let block_comment_derive = "\
#[derive(
  Debug,
  /* Multi-line block comment
     attached to Clone */
  Clone,
)]
pub struct BlockCommented;
";
  let block_diags = run_derives(block_comment_derive);
  assert_eq!(block_diags.len(), 1);
  assert!(
    block_diags[0].edits.is_empty(),
    "multi-line block comment inside derive must stay diagnostic-only"
  );
}
