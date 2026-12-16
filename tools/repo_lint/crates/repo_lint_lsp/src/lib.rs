//! LSP protocol bridge types, cached `WorkspaceSession`, JSON-RPC `stdio` server, and UTF-8 <->
//! UTF-16 position codecs over `repo_lint_core`.

#![forbid(unsafe_code)]

pub mod server;
pub mod session;
pub mod transport;
pub mod uri;

pub use self::session::{
  AnalyzedDocument,
  LSP_DIAGNOSTIC_SOURCE,
  LspDiagnostic,
  LspDocumentLink,
  LspPosition,
  LspRange,
  LspTextEdit,
  WorkspaceSession,
  apply_content_change,
  byte_offset_to_utf16_position,
  diagnostic_to_lsp,
  line_diagnostic_to_lsp,
  minimal_diff_text_edit,
  ranges_intersect,
  text_edit_to_lsp,
  utf16_position_to_byte_offset,
};

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
