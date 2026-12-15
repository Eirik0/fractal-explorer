use repo_lint_core::diagnostics::{ByteSpan, Diagnostic, TextEdit};
use repo_lint_core::vfs::RepoVfs;

use super::{
  LSP_DIAGNOSTIC_SOURCE,
  LspPosition,
  WorkspaceSession,
  byte_offset_to_utf16_position,
  diagnostic_to_lsp,
  text_edit_to_lsp,
  utf16_position_to_byte_offset,
};

const MINIMAL_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"repo_lint_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
";

#[test]
fn utf8_and_utf16_positions_round_trip_across_ascii_bmp_and_surrogate_pairs() {
  let src = "let a = 1;\nlet 🚀 = \"é\";\nend";
  for (byte_idx, ch) in src.char_indices() {
    let pos = byte_offset_to_utf16_position(src, byte_idx);
    let back = utf16_position_to_byte_offset(src, pos);
    assert_eq!(back, byte_idx, "mismatch at char {ch:?} (byte {byte_idx})");
  }
  let rocket_start = src.find('🚀').unwrap();
  let after_rocket = rocket_start + '🚀'.len_utf8();
  let pos_before = byte_offset_to_utf16_position(src, rocket_start);
  let pos_after = byte_offset_to_utf16_position(src, after_rocket);
  assert_eq!(pos_before, LspPosition { line: 1, character: 4 });
  assert_eq!(pos_after, LspPosition { line: 1, character: 6 });

  let crlf = "ab🚀\r\ncd\r\n";
  let cr_offset = crlf.find('\r').unwrap();
  assert_eq!(utf16_position_to_byte_offset(crlf, LspPosition { line: 0, character: 4 }), cr_offset);
  assert_eq!(
    utf16_position_to_byte_offset(crlf, LspPosition { line: 0, character: u32::MAX }),
    cr_offset
  );
  assert_eq!(
    utf16_position_to_byte_offset(crlf, LspPosition { line: 1, character: 0 }),
    cr_offset + 2
  );
}

#[test]
fn text_edit_and_diagnostic_decouple_highlight_span_from_fix_edits() {
  let src = "fn alpha() {}\nfn beta() {}\n";
  let beta_start = src.find("beta").unwrap();
  let edit = TextEdit::new("src/sample.rs", beta_start, beta_start + 4, "gamma");
  let lsp_edit = text_edit_to_lsp(src, &edit);
  assert_eq!(lsp_edit.range.start, LspPosition { line: 1, character: 3 });
  assert_eq!(lsp_edit.range.end, LspPosition { line: 1, character: 7 });
  assert_eq!(lsp_edit.new_text, "gamma");

  let cross_file_edit = TextEdit::new("src/other.rs", 20, 25, "ignored");
  let no_span =
    Diagnostic::error("src/sample.rs", 2, "sample-rule", "fix name").with_edit(cross_file_edit);
  let no_span_lsp = diagnostic_to_lsp(Some(src), &no_span);
  assert_eq!(no_span_lsp.source, LSP_DIAGNOSTIC_SOURCE);
  assert_eq!(no_span_lsp.range.start, LspPosition { line: 1, character: 0 });
  assert_eq!(no_span_lsp.range.end, LspPosition { line: 1, character: 0 });

  let spanned = Diagnostic::error("src/sample.rs", 2, "sample-rule", "fix name")
    .with_span(ByteSpan::new(beta_start, beta_start + 4))
    .with_edit(TextEdit::new("src/sample.rs", 0, 0, "// header\n"));
  let spanned_lsp = diagnostic_to_lsp(Some(src), &spanned);
  assert_eq!(spanned_lsp.range.start, LspPosition { line: 1, character: 3 });
  assert_eq!(spanned_lsp.range.end, LspPosition { line: 1, character: 7 });
  let encoded = serde_json::to_string(&spanned_lsp).unwrap();
  assert!(encoded.contains("\"sample-rule\""));
}

#[test]
fn workspace_session_analyzes_open_document_with_cached_policy_and_waivers() {
  let base = RepoVfs::from_utf8_memory([
    ("repo_lint.toml", MINIMAL_POLICY),
    (
      "repo_lint_waivers.toml",
      "[entries]\n\"src/other.rs\" = [\"rust-mod-cycle\"]\n\"src/waived.rs\" = [\"comment-hygiene\"]\n",
    ),
    ("src/untouched_dirty.rs", "// TODO: unrelated file\npub fn dirty() {}\n"),
    ("src/sample.rs", "pub fn alpha() -> u32 {\n  1\n}\n"),
    ("src/sample_test.rs", "#[test]\nfn sample_ok() {\n  assert_eq!(1, 1);\n}\n"),
    ("src/waived.rs", "// TODO: waived\npub fn waived() {}\n"),
    ("src/waived_test.rs", "#[test]\nfn waived_ok() {\n  assert_eq!(1, 1);\n}\n"),
  ]);
  let mut session = WorkspaceSession::new(base.clone()).unwrap();
  assert_eq!(session.config().general.max_directory_stems, 12);
  assert!(session.base_vfs().is_file("src/sample.rs"));

  let clean =
    session.analyze_open_document("src/sample.rs", "pub fn alpha() -> u32 {\n  1\n}\n").unwrap();
  assert!(clean.is_empty(), "expected zero diagnostics: {clean:?}");

  let waived = session
    .analyze_open_document("src/waived.rs", "// TODO: waived\npub fn waived() {}\n")
    .unwrap();
  assert!(
    waived.is_empty(),
    "expected waived rule to stay suppressed without stale-baseline: {waived:?}"
  );

  let dirty = session
    .analyze_open_document("src/sample.rs", "// TODO: remove\npub fn alpha() -> u32 {\n  1\n}\n")
    .unwrap();
  assert!(dirty.iter().any(|d| d.code == "comment-hygiene"), "{dirty:?}");

  let unsorted_manifest = session
    .analyze_open_document(
      "repo_lint.toml",
      "[general]\nagents_md_hard_max_bytes = 22000\nagents_md_path = \"AGENTS.md\"\nagents_md_soft_max_bytes = 15000\nbaseline_path = \"repo_lint_waivers.toml\"\nmax_directory_stems = 12\nmax_doc_fence_columns = 100\n\n[[thresholds]]\nfile = \"z.toml\"\nformat = \"toml\"\nkeys = [\"k\"]\n\n[[thresholds]]\nfile = \"a.toml\"\nformat = \"toml\"\nkeys = [\"k\"]\n",
    )
    .unwrap();
  assert!(unsorted_manifest.iter().any(|d| d.code == "config-sorted"), "{unsorted_manifest:?}");

  let broken_proof = session
    .analyze_open_document(
      "docs/proofs/math_01_demo.md",
      "# Demo\n\n## Broken Binding\n\n**Symbols:** `nonexistent_fn` in `src/sample.rs`.\n\nBody.\n",
    )
    .unwrap();
  assert!(broken_proof.iter().any(|d| d.code == "proof-symbol-parity"), "{broken_proof:?}");

  session.update_base_vfs(base).unwrap();
  assert!(session.base_vfs().is_file("src/waived.rs"));
}
