use super::{
  ByteSpan,
  Diagnostic,
  EditError,
  RepoPath,
  TextEdit,
  apply_text_edits,
  normalize_relative_path,
  select_non_overlapping_edits,
};

#[test]
fn apply_text_edits_handles_unsorted_non_overlapping_replacements_and_insertions() {
  let source = "alpha beta gamma";
  let path = RepoPath::new("a.txt");
  let edits = vec![
    TextEdit::new(&path, 11, 16, "GAMMA"),
    TextEdit::new(&path, 0, 5, "ALPHA"),
    TextEdit::new(&path, 10, 10, "!"),
  ];
  let updated = apply_text_edits(source, &edits).unwrap();
  assert_eq!(updated, "ALPHA beta! GAMMA");
}

#[test]
fn apply_text_edits_rejects_overlapping_and_duplicate_point_inserts() {
  let path = RepoPath::new("a.txt");
  let overlap = vec![TextEdit::new(&path, 0, 4, "x"), TextEdit::new(&path, 3, 6, "y")];
  assert!(matches!(apply_text_edits("abcdef", &overlap), Err(EditError::OverlappingEdits { .. })));

  let duplicate_insert = vec![TextEdit::new(&path, 2, 2, "x"), TextEdit::new(&path, 2, 2, "y")];
  assert!(matches!(
    apply_text_edits("abcdef", &duplicate_insert),
    Err(EditError::OverlappingEdits { .. })
  ));
}

#[test]
fn apply_text_edits_rejects_invalid_range_oob_and_non_utf8_boundary() {
  let path = RepoPath::new("a.txt");
  let reversed = vec![TextEdit::new(&path, 4, 2, "x")];
  assert!(matches!(apply_text_edits("abcdef", &reversed), Err(EditError::InvalidRange { .. })));

  let oob = vec![TextEdit::new(&path, 0, 10, "x")];
  assert!(matches!(apply_text_edits("abc", &oob), Err(EditError::OutOfBounds { .. })));

  let mid_char = vec![TextEdit::new(&path, 1, 2, "x")];
  assert!(matches!(apply_text_edits("éa", &mid_char), Err(EditError::InvalidUtf8Boundary { .. })));
}

#[test]
fn diagnostic_omits_empty_edits_in_json_and_normalizes_paths() {
  let lib_path = RepoPath::new("./src\\lib.rs");
  let plain = Diagnostic::error(&lib_path, 0, "sample-rule", "msg");
  let plain_json = serde_json::to_string(&plain).unwrap();
  assert!(!plain_json.contains("\"edits\""));
  assert!(!plain_json.contains("\"span\""));
  assert_eq!(plain.file.as_str(), "src/lib.rs");
  assert_eq!(plain.line, 1);

  let with_span_and_edit =
    plain.with_span(ByteSpan::new(2, 6)).with_edit(TextEdit::new(&lib_path, 0, 1, "x"));
  let edit_json = serde_json::to_string(&with_span_and_edit).unwrap();
  assert!(edit_json.contains("\"span\":{\"start\":2,\"end\":6}"), "{edit_json}");
  assert!(edit_json.contains("\"edits\""));

  let decoded: Diagnostic = serde_json::from_str(&edit_json).unwrap();
  assert_eq!(decoded.span, Some(ByteSpan::new(2, 6)));
  assert_eq!(decoded.span.map(ByteSpan::start), Some(2));
  assert_eq!(decoded.span.map(ByteSpan::end), Some(6));
  serde_json::from_str::<ByteSpan>("{\"start\":6,\"end\":2}").unwrap_err();
}

#[test]
#[should_panic(expected = "byte span start must not exceed end")]
fn byte_span_new_rejects_reversed_offsets() {
  assert_eq!(ByteSpan::new(5, 3).start(), 5);
}

#[test]
fn select_non_overlapping_edits_deduplicates_sibling_batches_and_defers_conflicts() {
  let source = "alpha beta gamma";
  let path = RepoPath::new("a.txt");
  let duplicate_a =
    Diagnostic::error(&path, 1, "r1", "m1").with_edit(TextEdit::new(&path, 0, 5, "ALPHA"));
  let duplicate_b =
    Diagnostic::error(&path, 2, "r1", "m2").with_edit(TextEdit::new(&path, 0, 5, "ALPHA"));
  let overlapping =
    Diagnostic::error(&path, 1, "r2", "m3").with_edit(TextEdit::new(&path, 3, 10, "CONFLICT"));
  let disjoint =
    Diagnostic::error(&path, 3, "r3", "m4").with_edit(TextEdit::new(&path, 11, 16, "GAMMA"));

  let selected = select_non_overlapping_edits(
    source,
    &RepoPath::new("./a.txt"),
    &[duplicate_a, duplicate_b, overlapping, disjoint],
  );
  assert_eq!(
    selected,
    vec![TextEdit::new(&path, 0, 5, "ALPHA"), TextEdit::new(&path, 11, 16, "GAMMA")]
  );
  assert_eq!(apply_text_edits(source, &selected).unwrap(), "ALPHA beta GAMMA");
}

#[test]
fn repo_path_enforces_non_empty_repo_contained_normal_form_and_shares_arc_storage() {
  let path = RepoPath::new(r".\./src\\topology//cspell.rs");
  assert_eq!(path.as_str(), "src/topology/cspell.rs");
  assert_eq!(path.parent_dir(), "src/topology");
  assert_eq!(path.file_name(), "cspell.rs");
  assert_eq!(path.file_stem(), "cspell");
  assert_eq!(path.extension(), Some("rs"));
  assert!(path.has_extension("RS"));
  assert!(!path.has_extension("ts"));
  assert_eq!(RepoPath::new("Cargo.toml").parent_dir(), "");
  assert_eq!(RepoPath::new("Cargo.toml").file_name(), "Cargo.toml");

  let dotfile = RepoPath::new(".gitignore");
  assert_eq!(dotfile.file_name(), ".gitignore");
  assert_eq!(dotfile.file_stem(), ".gitignore");
  assert_eq!(dotfile.extension(), None);
  assert!(!dotfile.has_extension("gitignore"));

  let dot_config = RepoPath::new("dir/.cspell.json");
  assert_eq!(dot_config.file_name(), ".cspell.json");
  assert_eq!(dot_config.file_stem(), ".cspell");
  assert_eq!(dot_config.extension(), Some("json"));
  assert!(dot_config.has_extension("json"));

  let multi_extension = RepoPath::new("ui/types.d.ts");
  assert_eq!(multi_extension.file_stem(), "types.d");
  assert_eq!(multi_extension.extension(), Some("ts"));

  let no_extension = RepoPath::new("Makefile");
  assert_eq!(no_extension.file_stem(), "Makefile");
  assert_eq!(no_extension.extension(), None);

  let trailing_dot = RepoPath::new("a.");
  assert_eq!(trailing_dot.file_stem(), "a");
  assert_eq!(trailing_dot.extension(), Some(""));

  assert_eq!(RepoPath::new("tools/./ci/config.py"), RepoPath::new("./tools/./ci/config.py"));
  assert_eq!(RepoPath::new("tools/./ci/config.py").as_str(), "tools/ci/config.py");
  assert_eq!(RepoPath::new("tools/ci/."), RepoPath::new("tools/ci/"));
  assert_eq!(RepoPath::new("tools/ci/").as_str(), "tools/ci");
  assert_eq!(RepoPath::new("tools/ci/").parent_dir(), "tools");
  assert_eq!(
    RepoPath::new("tools/dictionaries/../dictionaries/tooling-and-ci.txt").as_str(),
    "tools/dictionaries/tooling-and-ci.txt"
  );

  for invalid in ["", ".", "./", "/", "\\", "a/..", "../outside/file.rs", "a/../../outside.rs"] {
    assert!(RepoPath::try_new(invalid).is_err(), "expected try_new to reject '{invalid}'");
    let json_value = serde_json::to_string(invalid).unwrap();
    assert!(
      serde_json::from_str::<RepoPath>(&json_value).is_err(),
      "expected serde Deserialize to reject '{invalid}'"
    );
  }

  assert_eq!(normalize_relative_path("tools/./ci/"), "tools/ci/");
  assert_eq!(normalize_relative_path("tools/dictionaries/../ci/"), "tools/ci/");
  assert_eq!(normalize_relative_path("./"), "");

  let diagnostic = Diagnostic::error(&path, 4, "sample", "ok")
    .with_edit(TextEdit::new(&path, 0, 1, "x"))
    .with_waiver_target(&path);
  assert!(diagnostic.file.ptr_eq(&path));
  assert!(diagnostic.edits[0].path.ptr_eq(&path));
  assert!(diagnostic.waiver_key().ptr_eq(&path));

  let unnormalized_json =
    r#"{"file":"src/./nested/../lib.rs/","line":1,"rule":"r","severity":"error","message":"m"}"#;
  let decoded: Diagnostic = serde_json::from_str(unnormalized_json).unwrap();
  assert_eq!(decoded.file.as_str(), "src/lib.rs");
}

#[test]
#[should_panic(expected = "escapes above repository root")]
fn repo_path_new_panics_on_parent_escape() {
  assert_eq!(RepoPath::new("../escape.rs").as_str(), "");
}

#[test]
#[should_panic(expected = "path must not be empty")]
fn repo_path_new_panics_on_empty_path() {
  assert_eq!(RepoPath::new("./").as_str(), "");
}
