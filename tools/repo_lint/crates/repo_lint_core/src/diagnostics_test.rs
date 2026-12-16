use super::{
  ByteSpan,
  Diagnostic,
  EditError,
  TextEdit,
  apply_text_edits,
  group_edits_by_path,
  select_non_overlapping_edits,
};

#[test]
fn apply_text_edits_handles_unsorted_non_overlapping_replacements_and_insertions() {
  let src = "alpha beta gamma";
  let edits = vec![
    TextEdit::new("a.txt", 11, 16, "GAMMA"),
    TextEdit::new("a.txt", 0, 5, "ALPHA"),
    TextEdit::new("a.txt", 10, 10, "!"),
  ];
  let updated = apply_text_edits(src, &edits).unwrap();
  assert_eq!(updated, "ALPHA beta! GAMMA");
}

#[test]
fn apply_text_edits_rejects_overlapping_and_duplicate_point_inserts() {
  let overlap = vec![TextEdit::new("a.txt", 0, 4, "x"), TextEdit::new("a.txt", 3, 6, "y")];
  assert!(matches!(apply_text_edits("abcdef", &overlap), Err(EditError::OverlappingEdits { .. })));

  let dup_insert = vec![TextEdit::new("a.txt", 2, 2, "x"), TextEdit::new("a.txt", 2, 2, "y")];
  assert!(matches!(
    apply_text_edits("abcdef", &dup_insert),
    Err(EditError::OverlappingEdits { .. })
  ));
}

#[test]
fn apply_text_edits_rejects_invalid_range_oob_and_non_utf8_boundary() {
  let reversed = vec![TextEdit::new("a.txt", 4, 2, "x")];
  assert!(matches!(apply_text_edits("abcdef", &reversed), Err(EditError::InvalidRange { .. })));

  let oob = vec![TextEdit::new("a.txt", 0, 10, "x")];
  assert!(matches!(apply_text_edits("abc", &oob), Err(EditError::OutOfBounds { .. })));

  let mid_char = vec![TextEdit::new("a.txt", 1, 2, "x")];
  assert!(matches!(apply_text_edits("éa", &mid_char), Err(EditError::InvalidUtf8Boundary { .. })));
}

#[test]
fn diagnostic_omits_empty_edits_in_json_and_groups_by_normalized_path() {
  let plain = Diagnostic::error("./src\\lib.rs", 0, "sample-rule", "msg");
  let plain_json = serde_json::to_string(&plain).unwrap();
  assert!(!plain_json.contains("\"edits\""));
  assert!(!plain_json.contains("\"span\""));
  assert_eq!(plain.file, "src/lib.rs");
  assert_eq!(plain.line, 1);

  let with_span_and_edit =
    plain.with_span(ByteSpan::new(2, 6)).with_edit(TextEdit::new("./src\\lib.rs", 0, 1, "x"));
  let edit_json = serde_json::to_string(&with_span_and_edit).unwrap();
  assert!(edit_json.contains("\"span\":{\"start\":2,\"end\":6}"), "{edit_json}");
  assert!(edit_json.contains("\"edits\""));

  let decoded: Diagnostic = serde_json::from_str(&edit_json).unwrap();
  assert_eq!(decoded.span, Some(ByteSpan::new(2, 6)));
  assert_eq!(decoded.span.map(ByteSpan::start), Some(2));
  assert_eq!(decoded.span.map(ByteSpan::end), Some(6));
  serde_json::from_str::<ByteSpan>("{\"start\":6,\"end\":2}").unwrap_err();

  let grouped = group_edits_by_path(&with_span_and_edit.edits);
  assert_eq!(grouped.get("src/lib.rs").map(Vec::len), Some(1));
}

#[test]
#[should_panic(expected = "byte span start must not exceed end")]
fn byte_span_new_rejects_reversed_offsets() {
  assert_eq!(ByteSpan::new(5, 3).start(), 5);
}

#[test]
fn select_non_overlapping_edits_deduplicates_sibling_batches_and_defers_conflicts() {
  let src = "alpha beta gamma";
  let dup_a =
    Diagnostic::error("a.txt", 1, "r1", "m1").with_edit(TextEdit::new("a.txt", 0, 5, "ALPHA"));
  let dup_b =
    Diagnostic::error("a.txt", 2, "r1", "m2").with_edit(TextEdit::new("a.txt", 0, 5, "ALPHA"));
  let overlapping =
    Diagnostic::error("a.txt", 1, "r2", "m3").with_edit(TextEdit::new("a.txt", 3, 10, "CONFLICT"));
  let disjoint =
    Diagnostic::error("a.txt", 3, "r3", "m4").with_edit(TextEdit::new("a.txt", 11, 16, "GAMMA"));

  let selected =
    select_non_overlapping_edits(src, "./a.txt", &[dup_a, dup_b, overlapping, disjoint]);
  assert_eq!(
    selected,
    vec![TextEdit::new("a.txt", 0, 5, "ALPHA"), TextEdit::new("a.txt", 11, 16, "GAMMA")]
  );
  assert_eq!(apply_text_edits(src, &selected).unwrap(), "ALPHA beta GAMMA");
}
