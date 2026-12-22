//! Cached `WorkspaceSession`, LSP protocol DTOs, and UTF-8 <-> UTF-16 position codecs over
//! `tarski_core`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tarski_core::WatchedInputs;
use tarski_core::config::{
  DEFAULT_CONFIG_NAME,
  TarskiConfig,
  WaiverMap,
  filter_file_waivers,
  load_config_from_vfs,
  load_waivers_from_vfs,
};
use tarski_core::diagnostics::{Diagnostic, LintError, RepoPath, TextEdit};
use tarski_core::vfs::RepoVfs;

use crate::uri::path_to_file_uri_with_line;

pub const LSP_DIAGNOSTIC_SOURCE: &str = "tarski";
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LspDocumentLink {
  pub range: LspRange,
  pub target: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tooltip: Option<String>,
}

/// Combined raw `tarski_core::Diagnostic` list (carrying byte-span `edits`) and UTF-16
/// `LspDiagnostic` list for an analyzed open buffer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalyzedDocument {
  pub raw_diagnostics: Vec<Diagnostic>,
  pub lsp_diagnostics: Vec<LspDiagnostic>,
}

/// Rendered LSP `initialize.capabilities.experimental` watch globs and ignored directory segments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WatchConfig {
  pub watch_globs: Vec<String>,
  pub ignored_dirs: &'static [&'static str],
}

#[derive(Clone, Debug)]
enum SessionPolicyState {
  Ready { cfg: TarskiConfig, waivers: WaiverMap },
  ManifestError { manifest_rel: RepoPath, last_known_cfg: TarskiConfig },
}

/// Cached LSP workspace session holding an `Arc<[u8]>`-backed `RepoVfs` plus pre-parsed
/// `TarskiConfig` and rule waivers for `O(single_file)` `didOpen` / `didChange` analysis.
#[derive(Clone, Debug)]
pub struct WorkspaceSession {
  base_vfs: RepoVfs,
  policy: SessionPolicyState,
}

impl WorkspaceSession {
  /// Construct an empty pre-`initialize` placeholder session with zero disk I/O.
  #[must_use]
  pub fn empty() -> Self {
    Self {
      base_vfs: RepoVfs::default(),
      policy: SessionPolicyState::Ready { cfg: TarskiConfig::default(), waivers: BTreeMap::new() },
    }
  }

  /// Build a `WorkspaceSession` from `base_vfs`, capturing broken policy or waiver manifests in a
  /// degraded manifest-error state instead of aborting the LSP `initialize` handshake.
  #[must_use]
  pub fn from_vfs_resilient(base_vfs: RepoVfs) -> Self {
    let policy = build_resilient_policy_state(&base_vfs, TarskiConfig::default());
    Self { base_vfs, policy }
  }

  #[must_use]
  pub const fn base_vfs(&self) -> &RepoVfs {
    &self.base_vfs
  }

  /// Patch an already-tracked file inside `base_vfs` in `O(1)` memory without re-crawling disk,
  /// re-parsing cached policy/waiver manifests only when `path` is itself a policy or waiver
  /// manifest (and returning `false` when `path` is not yet tracked in `base_vfs`).
  pub fn patch_tracked_file(&mut self, path: &RepoPath, contents: Vec<u8>) -> bool {
    if !self.base_vfs.is_file(path) {
      return false;
    }
    let next_vfs = self.base_vfs.with_overlay(path, contents);
    if self.is_policy_or_waiver_manifest(path) {
      self.update_base_vfs_resilient(next_vfs);
    } else {
      self.base_vfs = next_vfs;
    }
    true
  }

  /// Replace `base_vfs` resiliently, retaining `last_known_cfg` and entering degraded
  /// manifest-error state if an on-disk policy or waiver manifest currently fails decoding.
  pub fn update_base_vfs_resilient(&mut self, base_vfs: RepoVfs) {
    let fallback_cfg = self.active_config().clone();
    self.policy = build_resilient_policy_state(&base_vfs, fallback_cfg);
    self.base_vfs = base_vfs;
  }

  /// Derive active repository-relative POSIX file-watcher globs and ignored directory segments
  /// from `tarski_core::watched_inputs` in a single pass.
  #[must_use]
  pub fn watch_config(&self) -> WatchConfig {
    let inputs = tarski_core::watched_inputs(self.active_config());
    WatchConfig { watch_globs: render_watch_globs(&inputs), ignored_dirs: inputs.ignored_dirs }
  }

  /// Overlay `text` for `path` onto `self.base_vfs` and return both raw `Diagnostic`s (for Quick
  /// Fix `TextEdit` extraction) and UTF-16 `LspDiagnostic`s.
  ///
  /// # Errors
  ///
  /// Returns `LintError` if `path` or an edited policy/waiver manifest fails decoding.
  pub fn analyze_open_document_full(
    &self,
    path: &RepoPath,
    text: &str,
  ) -> Result<AnalyzedDocument, LintError> {
    let overlaid = self.base_vfs.with_overlay(path, text.as_bytes().to_vec());
    let raw_diagnostics = if self.is_policy_or_waiver_manifest(path) {
      let live_cfg = match load_config_from_vfs(&overlaid) {
        Ok(cfg) => cfg,
        Err(LintError::Parse { path: err_path, message }) => {
          if &err_path == path {
            return Err(LintError::Parse { path: err_path, message });
          }
          return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
        }
        Err(err) => return Err(err),
      };
      let live_waivers = match load_waivers_from_vfs(&overlaid, &live_cfg.general.waivers_path) {
        Ok(waivers) => waivers,
        Err(LintError::Parse { path: err_path, message }) => {
          if &err_path == path {
            return Err(LintError::Parse { path: err_path, message });
          }
          return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
        }
        Err(err) => return Err(err),
      };
      let diagnostics = tarski_core::check_file(&overlaid, &live_cfg, path)?;
      filter_file_waivers(diagnostics, &live_waivers)
    } else {
      let SessionPolicyState::Ready { cfg, waivers } = &self.policy else {
        return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
      };
      let diagnostics = tarski_core::check_file(&overlaid, cfg, path)?;
      filter_file_waivers(diagnostics, waivers)
    };
    let lsp_diagnostics =
      raw_diagnostics.iter().map(|diagnostic| diagnostic_to_lsp(Some(text), diagnostic)).collect();
    Ok(AnalyzedDocument { raw_diagnostics, lsp_diagnostics })
  }

  /// Converge all auto-fixable `S0` edits for `(path, text)` into a single minimal UTF-16
  /// `LspTextEdit` suitable for `source.fixAll.tarski`.
  ///
  /// # Errors
  ///
  /// Returns `LintError` if `path` fails decoding or edit application.
  pub fn compute_fix_all_edit(
    &self,
    path: &RepoPath,
    text: &str,
  ) -> Result<Option<LspTextEdit>, LintError> {
    let overlaid = self.base_vfs.with_overlay(path, text.as_bytes().to_vec());
    let (active_cfg, active_waivers) = if self.is_policy_or_waiver_manifest(path) {
      let live_cfg = load_config_from_vfs(&overlaid)?;
      let live_waivers = load_waivers_from_vfs(&overlaid, &live_cfg.general.waivers_path)?;
      (live_cfg, live_waivers)
    } else {
      let SessionPolicyState::Ready { cfg, waivers } = &self.policy else {
        return Ok(None);
      };
      (cfg.clone(), waivers.clone())
    };
    let (fixed_text, _) =
      tarski_core::fix_file_in_vfs(&overlaid, &active_cfg, path, &active_waivers)?;
    Ok(minimal_diff_text_edit(text, &fixed_text))
  }

  /// Resolve clickable `<id>#<slug>` `proof-ref:` `DocumentLink`s inside `(path, text)`.
  ///
  /// # Errors
  ///
  /// Returns `LintError` if `path` or a proof corpus document fails UTF-8 decoding.
  pub fn resolve_document_links(
    &self,
    repo_root: &Path,
    path: &RepoPath,
    text: &str,
  ) -> Result<Vec<LspDocumentLink>, LintError> {
    let overlaid = self.base_vfs.with_overlay(path, text.as_bytes().to_vec());
    let raw_links =
      tarski_core::resolve_proof_links_in_file(&overlaid, self.active_config(), path)?;
    let mut out = Vec::with_capacity(raw_links.len());
    for link in raw_links {
      let target_abs = repo_root.join(&link.target_file);
      let Some(target_uri) = path_to_file_uri_with_line(&target_abs, link.target_line) else {
        continue;
      };
      out.push(LspDocumentLink {
        range: LspRange {
          start: byte_offset_to_utf16_position(text, link.span.start()),
          end: byte_offset_to_utf16_position(text, link.span.end()),
        },
        target: target_uri,
        tooltip: Some(format!(
          "{}#{} — {} ({}:{})",
          link.target_id, link.target_slug, link.target_title, link.target_file, link.target_line
        )),
      });
    }
    Ok(out)
  }

  fn is_policy_or_waiver_manifest(&self, path: &RepoPath) -> bool {
    let broken_match = matches!(
      &self.policy,
      SessionPolicyState::ManifestError { manifest_rel, .. } if manifest_rel == path
    );
    broken_match || self.active_config().is_policy_or_waiver_manifest(path)
  }

  const fn active_config(&self) -> &TarskiConfig {
    match &self.policy {
      SessionPolicyState::Ready { cfg, .. } => cfg,
      SessionPolicyState::ManifestError { last_known_cfg, .. } => last_known_cfg,
    }
  }
}

/// Convert a `tarski_core::Diagnostic` into an LSP diagnostic payload, deriving highlight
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

/// Compute a single minimal prefix/suffix-trimmed UTF-16 `LspTextEdit` transforming `before` into
/// `after`, returning `None` when `before == after`.
#[must_use]
pub fn minimal_diff_text_edit(before: &str, after: &str) -> Option<LspTextEdit> {
  if before == after {
    return None;
  }
  let prefix_bytes = before.bytes().zip(after.bytes()).take_while(|(a, b)| a == b).count();
  let start = before.floor_char_boundary(prefix_bytes);

  let rem_before = &before[start..];
  let rem_after = &after[start..];
  let suffix_bytes =
    rem_before.bytes().rev().zip(rem_after.bytes().rev()).take_while(|(a, b)| a == b).count();
  let raw_end_before = before.len() - suffix_bytes;
  let end_before = before.ceil_char_boundary(raw_end_before);
  let trimmed_suffix = before.len() - end_before;
  let end_after = after.len() - trimmed_suffix;

  Some(LspTextEdit {
    range: LspRange {
      start: byte_offset_to_utf16_position(before, start),
      end: byte_offset_to_utf16_position(before, end_before),
    },
    new_text: after[start..end_after].to_owned(),
  })
}

/// Apply a full (`range: None`) or incremental UTF-16 ranged `didChange` edit to `current`.
#[must_use]
pub fn apply_content_change(current: &str, range: Option<LspRange>, replacement: &str) -> String {
  let Some(lsp_range) = range else {
    return replacement.to_owned();
  };
  let start = utf16_position_to_byte_offset(current, lsp_range.start);
  let end = utf16_position_to_byte_offset(current, lsp_range.end).max(start);
  let mut updated = String::with_capacity(current.len() - (end - start) + replacement.len());
  updated.push_str(&current[..start]);
  updated.push_str(replacement);
  updated.push_str(&current[end..]);
  updated
}

/// Check whether a code-action request `query` range intersects `diag_range` (including zero-width
/// line-start diagnostics when the cursor is on that line).
#[must_use]
pub fn ranges_intersect(query: LspRange, diag_range: LspRange) -> bool {
  if diag_range.start == diag_range.end && diag_range.start.character == 0 {
    let diag_line = diag_range.start.line;
    return query.start.line <= diag_line && diag_line <= query.end.line;
  }
  query.start <= diag_range.end && diag_range.start <= query.end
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

fn build_resilient_policy_state(
  base_vfs: &RepoVfs,
  fallback_cfg: TarskiConfig,
) -> SessionPolicyState {
  match load_config_from_vfs(base_vfs) {
    Ok(cfg) => match load_waivers_from_vfs(base_vfs, &cfg.general.waivers_path) {
      Ok(waivers) => SessionPolicyState::Ready { cfg, waivers },
      Err(LintError::Parse { path, .. }) => {
        SessionPolicyState::ManifestError { manifest_rel: path, last_known_cfg: cfg }
      }
      Err(_) => SessionPolicyState::ManifestError {
        manifest_rel: cfg.general.waivers_path.clone(),
        last_known_cfg: cfg,
      },
    },
    Err(LintError::Parse { path, .. }) => {
      SessionPolicyState::ManifestError { manifest_rel: path, last_known_cfg: fallback_cfg }
    }
    Err(_) => SessionPolicyState::ManifestError {
      manifest_rel: RepoPath::new(DEFAULT_CONFIG_NAME),
      last_known_cfg: fallback_cfg,
    },
  }
}

fn render_watch_globs(inputs: &WatchedInputs) -> Vec<String> {
  let mut globs = BTreeSet::new();
  for file in &inputs.exact_files {
    globs.insert(file.as_str().to_owned());
  }
  for dir in &inputs.markdown_dirs {
    globs.insert(format!("{dir}/**/*.md"));
  }
  for (dir, ext) in &inputs.flat_dir_extensions {
    globs.insert(format!("{dir}/*.{ext}"));
  }

  let tree_suffix = render_tree_suffix(inputs.tree_filenames, &inputs.tree_extensions);
  if inputs.workspace_wide_trees {
    globs.insert(format!("**/{tree_suffix}"));
  } else {
    for root in &inputs.tree_roots {
      globs.insert(format!("{root}/**/{tree_suffix}"));
    }
    for pat in &inputs.target_path_globs {
      globs.insert(pat.clone());
    }
  }
  globs.into_iter().collect()
}

fn render_tree_suffix(filenames: &[&str], extensions: &[&str]) -> String {
  let mut parts = Vec::with_capacity(filenames.len() + extensions.len());
  for &name in filenames {
    parts.push(name.to_owned());
  }
  for &ext in extensions {
    parts.push(format!("*.{ext}"));
  }
  format!("{{{}}}", parts.join(","))
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
