use super::{LSP_DIAGNOSTIC_SOURCE, LspPosition, byte_offset_to_utf16_position};

#[test]
fn crate_root_reexports_session_codecs_and_diagnostic_source() {
  assert_eq!(LSP_DIAGNOSTIC_SOURCE, "repo_lint");
  assert_eq!(byte_offset_to_utf16_position("hi\nx", 4), LspPosition { line: 1, character: 1 });
}
