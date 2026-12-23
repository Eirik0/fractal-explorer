use super::{check_comment_text, is_test_like_path, is_test_suite_path, scan_rust_comment_spans};
use crate::diagnostics::RepoPath;

fn scan_rust_comments(source: &str) -> Vec<(usize, String)> {
  scan_rust_comment_spans(source).into_iter().map(|entry| (entry.line, entry.text)).collect()
}

#[test]
fn scans_rust_comments_ignoring_string_literals_and_flags_banners_and_todos() {
  let source = "\
let a = \"// not a comment\";
let b = r#\"/* raw */\"#;
/* outer /* inner */ end */
// TODO: tracked
";
  let comments = scan_rust_comments(source);
  assert_eq!(comments.len(), 2);
  assert_eq!(comments[0].0, 3);
  assert_eq!(comments[1].0, 4);

  let mut diagnostics = Vec::new();
  let lib_path = RepoPath::new("crates/demo/src/lib.rs");
  check_comment_text(&lib_path, 1, "// ===== Section =====", &mut diagnostics);
  check_comment_text(&lib_path, 2, &comments[1].1, &mut diagnostics);
  assert_eq!(diagnostics.len(), 2);
  assert!(is_test_like_path("crates/demo/src/foo_test.rs"));
  assert!(is_test_suite_path("crates/demo/src/foo_test.rs"));
  assert!(is_test_like_path("crates/demo/src/testing/fake_dom.ts"));
  assert!(!is_test_suite_path("crates/demo/src/testing/fake_dom.ts"));
  assert!(is_test_like_path("crates/demo/src/testing.rs"));
  assert!(!is_test_suite_path("crates/demo/src/testing.rs"));
  assert!(is_test_like_path("crates/demo/src/foo_test/testing.rs"));
  assert!(!is_test_suite_path("crates/demo/src/foo_test/testing.rs"));
  assert!(!is_test_like_path("crates/demo/src/attesting.rs"));
  assert!(is_test_suite_path("crates/demo/src/testing/fake_dom_test.ts"));
  assert!(!is_test_like_path("crates/demo/src/dom_test_support.ts"));
  assert!(!is_test_like_path("crates/demo/src/probe.test.ts"));
  assert!(!is_test_like_path("crates/demo/src/test.utils.ts"));
  assert!(!is_test_like_path("crates/demo/src/foo.rs"));
}

#[test]
fn preserves_comment_scanning_across_char_byte_char_c_raw_strings_and_lifetimes() {
  let source = "\
fn parse<'a>(s: &'a str, ch: char, byte: u8) -> &'static str {
  let is_quote = ch == '\"' || byte == b'\"' || ch == '\\'' || byte == b'\\'' || ch == '\\u{2014}';
  let cstr = cr#\"// not a c-string comment\"#;
  let url = \"https://example.com/a//b\";
  // proof-ref: math_01#real-comment
  let _ = (s, is_quote, cstr, url);
  \"ok\"
}
";
  let comments = scan_rust_comments(source);
  assert_eq!(comments, vec![(5, "// proof-ref: math_01#real-comment".to_owned())]);
}
