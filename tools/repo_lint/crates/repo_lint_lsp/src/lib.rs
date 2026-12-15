//! LSP protocol bridge types, cached `WorkspaceSession`, and UTF-8 <-> UTF-16 position codecs over
//! `repo_lint_core`.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use repo_lint_core::config::{
  DEFAULT_CONFIG_NAME,
  RepoLintConfig,
  filter_file_baseline,
  load_config_from_vfs,
  load_non_py_baseline_from_vfs,
};
use repo_lint_core::diagnostics::{Diagnostic, LintError, TextEdit, normalize_rel_path};
use repo_lint_core::vfs::RepoVfs;
use serde::{Deserialize, Serialize};

pub const LSP_DIAGNOSTIC_SOURCE: &str = "repo_lint";
const LSP_SEVERITY_ERROR: u8 = 1;
const LSP_SEVERITY_WARNING: u8 = 2;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct LspPosition {
  pub line: u32,
  pub character: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LspRange {
  pub start: LspPosition,
  pub end: LspPosition,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LspTextEdit {
  pub range: LspRange,
  pub new_text: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LspDiagnostic {
  pub range: LspRange,
  pub severity: u8,
  pub code: String,
  pub source: String,
  pub message: String,
}

/// Cached LSP workspace session holding an `Arc<[u8]>`-backed `RepoVfs` plus pre-parsed
/// `RepoLintConfig` and waiver baseline for `O(single_file)` `didOpen` / `didChange` analysis.
#[derive(Clone, Debug)]
pub struct WorkspaceSession {
  base_vfs: RepoVfs,
  cfg: RepoLintConfig,
  baseline: BTreeMap<String, BTreeSet<String>>,
}

impl WorkspaceSession {
  /// Parse policy and waiver manifests once from `base_vfs` to initialize a workspace session.
  ///
  /// # Errors
  ///
  /// Returns `LintError` when `repo_lint.toml`, `project.toml`, or the waiver baseline fails
  /// decoding.
  pub fn new(base_vfs: RepoVfs) -> Result<Self, LintError> {
    let cfg = load_config_from_vfs(&base_vfs)?;
    let baseline = load_non_py_baseline_from_vfs(&base_vfs, &cfg.general.baseline_path)?;
    Ok(Self { base_vfs, cfg, baseline })
  }

  #[must_use]
  pub const fn base_vfs(&self) -> &RepoVfs {
    &self.base_vfs
  }

  #[must_use]
  pub const fn config(&self) -> &RepoLintConfig {
    &self.cfg
  }

  /// Replace the underlying workspace `RepoVfs` snapshot and refresh cached manifests.
  ///
  /// # Errors
  ///
  /// Returns `LintError` when the updated snapshot's policy or waiver manifests fail decoding.
  pub fn update_base_vfs(&mut self, base_vfs: RepoVfs) -> Result<(), LintError> {
    *self = Self::new(base_vfs)?;
    Ok(())
  }

  /// Overlay an unsaved editor buffer for `rel_path` onto `self.base_vfs` and run file-scoped `S0`
  /// analysis using cached policy and waiver state.
  ///
  /// # Errors
  ///
  /// Returns `LintError` if `rel_path` or an edited policy/waiver manifest fails decoding.
  pub fn analyze_open_document(
    &self,
    rel_path: &str,
    text: &str,
  ) -> Result<Vec<LspDiagnostic>, LintError> {
    let norm = normalize_rel_path(rel_path);
    let overlaid = self.base_vfs.with_overlay(&norm, text.as_bytes().to_vec());
    let raw_diags = if self.is_policy_or_waiver_manifest(&norm) {
      let live_cfg = load_config_from_vfs(&overlaid)?;
      let live_baseline =
        load_non_py_baseline_from_vfs(&overlaid, &live_cfg.general.baseline_path)?;
      let diags = repo_lint_core::check_file(&overlaid, &live_cfg, &norm)?;
      filter_file_baseline(diags, &live_baseline)
    } else {
      let diags = repo_lint_core::check_file(&overlaid, &self.cfg, &norm)?;
      filter_file_baseline(diags, &self.baseline)
    };
    Ok(raw_diags.iter().map(|diag| diagnostic_to_lsp(Some(text), diag)).collect())
  }

  fn is_policy_or_waiver_manifest(&self, norm_path: &str) -> bool {
    norm_path == DEFAULT_CONFIG_NAME
      || norm_path == self.cfg.general.project_manifest_path
      || norm_path == self.cfg.general.baseline_path
  }
}

/// Convert a `repo_lint_core::Diagnostic` into an LSP diagnostic payload, deriving highlight
/// ranges strictly from `diag.span` (never `diag.edits`).
#[must_use]
pub fn diagnostic_to_lsp(source: Option<&str>, diag: &Diagnostic) -> LspDiagnostic {
  let range = diag.span.and_then(|span| {
    source.map(|src| LspRange {
      start: byte_offset_to_utf16_position(src, span.start()),
      end: byte_offset_to_utf16_position(src, span.end()),
    })
  });
  let fallback_line = u32::try_from(diag.line.saturating_sub(1)).unwrap_or(u32::MAX);
  let fallback_pos = LspPosition { line: fallback_line, character: 0 };
  let severity = if diag.severity == "warning" { LSP_SEVERITY_WARNING } else { LSP_SEVERITY_ERROR };
  LspDiagnostic {
    range: range.unwrap_or(LspRange { start: fallback_pos, end: fallback_pos }),
    severity,
    code: diag.rule.clone(),
    source: LSP_DIAGNOSTIC_SOURCE.to_owned(),
    message: diag.message.clone(),
  }
}

/// Convert a byte-span `TextEdit` into a UTF-16 `LspTextEdit`.
#[must_use]
pub fn text_edit_to_lsp(source: &str, edit: &TextEdit) -> LspTextEdit {
  LspTextEdit {
    range: LspRange {
      start: byte_offset_to_utf16_position(source, edit.start),
      end: byte_offset_to_utf16_position(source, edit.end),
    },
    new_text: edit.replacement.clone(),
  }
}

/// Convert a UTF-8 byte offset inside `source` into a 0-based UTF-16 `LspPosition`.
#[must_use]
pub fn byte_offset_to_utf16_position(source: &str, byte_offset: usize) -> LspPosition {
  let clamped = source.floor_char_boundary(byte_offset);
  let mut line = 0u32;
  let mut character = 0u32;
  for ch in source[..clamped].chars() {
    if ch == '\n' {
      line = line.saturating_add(1);
      character = 0;
    } else if ch != '\r' {
      let units = u32::try_from(ch.len_utf16()).unwrap_or(1);
      character = character.saturating_add(units);
    }
  }
  LspPosition { line, character }
}

/// Convert a 0-based UTF-16 `LspPosition` back into a clamped UTF-8 byte offset inside `source`.
#[must_use]
pub fn utf16_position_to_byte_offset(source: &str, pos: LspPosition) -> usize {
  let mut line = 0u32;
  let mut character = 0u32;
  for (byte_idx, ch) in source.char_indices() {
    if line == pos.line && character >= pos.character {
      return byte_idx;
    }
    if ch == '\r' && line == pos.line && source.as_bytes().get(byte_idx + 1) == Some(&b'\n') {
      return byte_idx;
    }
    if ch == '\n' {
      if line == pos.line {
        return byte_idx;
      }
      line = line.saturating_add(1);
      character = 0;
    } else if ch != '\r' {
      let units = u32::try_from(ch.len_utf16()).unwrap_or(1);
      character = character.saturating_add(units);
    }
  }
  source.len()
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
