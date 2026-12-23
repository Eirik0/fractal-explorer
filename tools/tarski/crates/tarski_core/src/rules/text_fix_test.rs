use super::{
  LineIndex,
  SourceLineContext,
  blank_line_insertion_edit,
  claim_attached_comment_start_line,
  claim_spanned_comment_start_line,
  detect_newline,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_comma_normalized_slots,
  permute_slots,
};
use crate::diagnostics::{ByteSpan, RepoPath, apply_text_edits};

#[test]
fn detects_lf_and_crlf_line_endings_and_indexes_lines() {
  assert_eq!(detect_newline("a\nb\n"), "\n");
  assert_eq!(detect_newline("a\r\nb\r\n"), "\r\n");
  assert_eq!(detect_newline("single"), "\n");

  let crlf = "  first\r\n\r\n    third\r\n";
  let index = LineIndex::new(crlf);
  assert_eq!(index.line_count(), 4);
  assert_eq!(index.line_text(crlf, 1), "  first");
  assert_eq!(index.line_indent(crlf, 1), "  ");
  assert!(index.is_blank_line(crlf, 2));
  assert!(index.has_blank_line_between(crlf, 1, 3));
  assert!(!index.has_blank_line_between(crlf, 1, 2));
  assert_eq!(index.line_text(crlf, 3), "    third");
  assert_eq!(index.line_indent(crlf, 3), "    ");
  assert_eq!(index.line_at_offset(0), 1);
  assert_eq!(index.line_at_offset(12), 3);
}

#[test]
fn blank_line_insertion_preserves_leading_and_trailing_comments_and_same_line_items() {
  let source = "fn one() {} // note on one\n// note on two\nfn two() {}\n";
  let lines = LineIndex::new(source);
  let comment_one = ByteSpan::new(12, 26);
  let comment_two = ByteSpan::new(27, 41);
  let lib_path = RepoPath::new("src/lib.rs");
  let context = SourceLineContext { path: &lib_path, source, lines: &lines };
  let edit = blank_line_insertion_edit(&context, 11, 42, &[comment_one, comment_two]);
  let fixed = apply_text_edits(source, &[edit]).unwrap();
  assert_eq!(fixed, "fn one() {} // note on one\n\n// note on two\nfn two() {}\n");

  let same_line = "  fn one() {} fn two() {}\n";
  let same_index = LineIndex::new(same_line);
  let same_context = SourceLineContext { path: &lib_path, source: same_line, lines: &same_index };
  let same_edit = blank_line_insertion_edit(&same_context, 13, 14, &[]);
  let same_fixed = apply_text_edits(same_line, &[same_edit]).unwrap();
  assert_eq!(same_fixed, "  fn one() {}\n\n  fn two() {}\n");
}

#[test]
fn trivia_attachment_barrier_cut_and_slot_permutation_behave_deterministically() {
  let source = "# banner\n\n# attached a\n# attached b\nval = 1\n";
  let lines = LineIndex::new(source);
  let start =
    claim_attached_comment_start_line(&lines, source, 5, 1, |l| l.trim().starts_with('#'));
  assert_eq!(start, 3);
  assert!(gap_has_unattached_comment(&lines, source, 1, start - 1, |l| l.trim().starts_with('#')));
  assert!(!gap_has_unattached_comment(&lines, source, 2, start - 1, |l| l.trim().starts_with('#')));

  assert!(!permutation_crosses_barrier(&[1, 0, 2], 1));
  assert!(permutation_crosses_barrier(&[2, 0, 1], 1));

  let text = "b, a, c";
  let slots = [ByteSpan::new(0, 1), ByteSpan::new(3, 4), ByteSpan::new(6, 7)];
  let sorted = ["a".to_owned(), "b".to_owned(), "c".to_owned()];
  let edits = permute_slots(&RepoPath::new("demo.txt"), text, &slots, &sorted);
  assert_eq!(edits.len(), 2);
  assert_eq!(apply_text_edits(text, &edits).unwrap(), "a, b, c");

  let block_comment_source = "/* multi\n   line */\nitem\n";
  let block_lines = LineIndex::new(block_comment_source);
  let block_span = ByteSpan::new(0, 19);
  assert_eq!(
    claim_spanned_comment_start_line(&block_lines, block_comment_source, &[block_span], 3, 1),
    1
  );

  let comma_source = "  b, // second\n  a\n";
  let comma_lines = LineIndex::new(comma_source);
  let demo_json = RepoPath::new("demo.json");
  let comma_context =
    SourceLineContext { path: &demo_json, source: comma_source, lines: &comma_lines };
  let comma_slots = [ByteSpan::new(0, 14), ByteSpan::new(15, 18)];
  let parts =
    [("  b".to_owned(), true, " // second".to_owned()), ("  a".to_owned(), false, String::new())];
  let comma_edits = permute_comma_normalized_slots(&comma_context, &comma_slots, &parts, &[1, 0]);
  assert_eq!(apply_text_edits(comma_source, &comma_edits).unwrap(), "  a,\n  b // second\n");
}
