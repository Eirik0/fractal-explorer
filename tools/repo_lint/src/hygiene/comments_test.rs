use super::{check_comment_text, is_test_like_path, scan_rust_comments};

#[test]
fn scans_rust_comments_ignoring_string_literals_and_flags_banners_and_todos() {
  let src = "let a = \"// not a comment\";\nlet b = r#\"/* raw */\"#;\n/* outer /* inner */ end */\n// TODO: tracked\n";
  let comments = scan_rust_comments(src);
  assert_eq!(comments.len(), 2);
  assert_eq!(comments[0].0, 3);
  assert_eq!(comments[1].0, 4);

  let mut diags = Vec::new();
  check_comment_text("crates/demo/src/lib.rs", 1, "// ===== Section =====", &mut diags);
  check_comment_text("crates/demo/src/lib.rs", 2, &comments[1].1, &mut diags);
  assert_eq!(diags.len(), 2);
  assert!(is_test_like_path("crates/demo/src/foo_test.rs"));
  assert!(!is_test_like_path("crates/demo/src/foo.rs"));
}
