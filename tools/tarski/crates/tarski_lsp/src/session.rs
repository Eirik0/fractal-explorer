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
  peek_ignore_policy,
};
use tarski_core::diagnostics::{Diagnostic, RepoPath, TarskiError, TextEdit};
use tarski_core::vfs::{
  GITIGNORE_FILE_NAME,
  IgnoreMatcher,
  IgnorePolicy,
  RepoVfs,
  is_ignored_walk_path,
};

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
  Ready { config: TarskiConfig, waivers: WaiverMap },
  ManifestError { manifest_path: RepoPath, last_known_config: TarskiConfig },
}

/// Cached LSP workspace session holding an `Arc<[u8]>`-backed `RepoVfs`, compiled `IgnoreMatcher`,
/// and pre-parsed `TarskiConfig` / rule waivers for `O(single_file)` `didOpen` / `didChange`
/// analysis.
#[derive(Clone, Debug)]
pub struct WorkspaceSession {
  base_vfs: RepoVfs,
  ignore_matcher: IgnoreMatcher,
  policy: SessionPolicyState,
}

impl WorkspaceSession {
  /// Construct an empty pre-`initialize` placeholder session with zero disk I/O.
  #[must_use]
  pub fn empty() -> Self {
    Self {
      base_vfs: RepoVfs::default(),
      ignore_matcher: IgnoreMatcher::default(),
      policy: SessionPolicyState::Ready {
        config: TarskiConfig::default(),
        waivers: BTreeMap::new(),
      },
    }
  }

  /// Build a `WorkspaceSession` from `base_vfs`, capturing broken policy or waiver manifests in a
  /// degraded manifest-error state instead of aborting the LSP `initialize` handshake.
  #[must_use]
  pub fn from_vfs_resilient(base_vfs: RepoVfs) -> Self {
    let ignore_matcher = IgnoreMatcher::from_vfs(&base_vfs, peek_ignore_policy_from_vfs(&base_vfs));
    let policy = build_resilient_policy_state(&base_vfs, TarskiConfig::default());
    Self { base_vfs, ignore_matcher, policy }
  }

  #[must_use]
  pub const fn base_vfs(&self) -> &RepoVfs {
    &self.base_vfs
  }

  /// Return `true` when saving `path` with `saved_text` changes ignore discovery rules and
  /// requires reloading the workspace snapshot from disk instead of an in-place overlay.
  #[must_use]
  pub fn requires_full_reload_on_save(&self, path: &RepoPath, saved_text: &str) -> bool {
    if is_ignored_walk_path(path) {
      return false;
    }
    if path.file_name() == GITIGNORE_FILE_NAME {
      return self.ignore_matcher.policy().uses_gitignore();
    }
    path.as_str() == DEFAULT_CONFIG_NAME
      && peek_ignore_policy(saved_text) != self.ignore_matcher.policy()
  }

  /// Return `true` when an external filesystem watch event on `path` may affect workspace
  /// analysis or ignore discovery and therefore requires reloading `base_vfs`.
  #[must_use]
  pub fn should_reload_on_watched_path(&self, path: &RepoPath) -> bool {
    if is_ignored_walk_path(path) {
      return false;
    }
    path.file_name() == GITIGNORE_FILE_NAME
      || path.as_str() == DEFAULT_CONFIG_NAME
      || !self.is_ignored_path(path)
  }

  /// Replace `base_vfs` with a disk-reloaded snapshot after `didSave`, overlaying an open
  /// non-ignored (or already-tracked) buffer without promoting untracked ignored files.
  pub fn apply_reloaded_vfs_after_save(
    &mut self,
    mut loaded: RepoVfs,
    path: &RepoPath,
    open_text: Option<&str>,
  ) {
    if let Some(text) = open_text {
      let effective_policy = if path.as_str() == DEFAULT_CONFIG_NAME {
        peek_ignore_policy(text)
      } else {
        peek_ignore_policy_from_vfs(&loaded)
      };
      let matcher = IgnoreMatcher::from_vfs(&loaded, effective_policy);
      if !matcher.is_ignored_in(&loaded, path) {
        loaded = loaded.with_overlay(path, text.as_bytes().to_vec());
      }
    }
    self.update_base_vfs_resilient(loaded);
  }

  /// Patch an already-tracked file inside `base_vfs` in `O(1)` memory without re-crawling disk,
  /// re-parsing cached policy/waiver manifests only when `path` is itself a policy or waiver
  /// manifest (and returning `false` when `path` is not yet tracked in `base_vfs`).
  pub fn patch_tracked_file(&mut self, path: &RepoPath, contents: Vec<u8>) -> bool {
    if !self.base_vfs.is_file(path) || is_ignored_walk_path(path) {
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

  /// Replace `base_vfs` resiliently, retaining `last_known_config` and entering degraded
  /// manifest-error state if an on-disk policy or waiver manifest currently fails decoding.
  pub fn update_base_vfs_resilient(&mut self, base_vfs: RepoVfs) {
    let fallback_config = self.active_config().clone();
    self.ignore_matcher =
      IgnoreMatcher::from_vfs(&base_vfs, peek_ignore_policy_from_vfs(&base_vfs));
    self.policy = build_resilient_policy_state(&base_vfs, fallback_config);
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
  /// Returns `TarskiError` if `path` or an edited policy/waiver manifest fails decoding.
  pub fn analyze_open_document_full(
    &self,
    path: &RepoPath,
    text: &str,
  ) -> Result<AnalyzedDocument, TarskiError> {
    if self.is_ignored_path(path) {
      return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
    }
    let overlaid = self.base_vfs.with_overlay(path, text.as_bytes().to_vec());
    let raw_diagnostics = if self.is_policy_or_waiver_manifest(path) {
      let live_config = match load_config_from_vfs(&overlaid) {
        Ok(config) => config,
        Err(TarskiError::Parse { path: error_path, message }) => {
          if &error_path == path {
            return Err(TarskiError::Parse { path: error_path, message });
          }
          return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
        }
        Err(error) => return Err(error),
      };
      let live_waivers = match load_waivers_from_vfs(&overlaid, &live_config.general.waivers_path) {
        Ok(waivers) => waivers,
        Err(TarskiError::Parse { path: error_path, message }) => {
          if &error_path == path {
            return Err(TarskiError::Parse { path: error_path, message });
          }
          return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
        }
        Err(error) => return Err(error),
      };
      let diagnostics = tarski_core::check_file(&overlaid, &live_config, path)?;
      filter_file_waivers(diagnostics, &live_waivers)
    } else {
      let SessionPolicyState::Ready { config, waivers } = &self.policy else {
        return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
      };
      let diagnostics = tarski_core::check_file(&overlaid, config, path)?;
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
  /// Returns `TarskiError` if `path` fails decoding or edit application.
  pub fn compute_fix_all_edit(
    &self,
    path: &RepoPath,
    text: &str,
  ) -> Result<Option<LspTextEdit>, TarskiError> {
    if self.is_ignored_path(path) {
      return Ok(None);
    }
    let overlaid = self.base_vfs.with_overlay(path, text.as_bytes().to_vec());
    let (active_config, active_waivers) = if self.is_policy_or_waiver_manifest(path) {
      let live_config = load_config_from_vfs(&overlaid)?;
      let live_waivers = load_waivers_from_vfs(&overlaid, &live_config.general.waivers_path)?;
      (live_config, live_waivers)
    } else {
      let SessionPolicyState::Ready { config, waivers } = &self.policy else {
        return Ok(None);
      };
      (config.clone(), waivers.clone())
    };
    let (fixed_text, _) =
      tarski_core::fix_file_in_vfs(&overlaid, &active_config, path, &active_waivers)?;
    Ok(minimal_diff_text_edit(text, &fixed_text))
  }

  /// Resolve clickable `<id>#<slug>` `proof-ref:` `DocumentLink`s inside `(path, text)`.
  ///
  /// # Errors
  ///
  /// Returns `TarskiError` if `path` or a proof corpus document fails UTF-8 decoding.
  pub fn resolve_document_links(
    &self,
    repo_root: &Path,
    path: &RepoPath,
    text: &str,
  ) -> Result<Vec<LspDocumentLink>, TarskiError> {
    if self.is_ignored_path(path) {
      return Ok(Vec::new());
    }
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

  /// Return `true` when `path` is ignored against `self.base_vfs`, honoring Git tracked-file
  /// precedence via `tarski_core::vfs::IgnoreMatcher::is_ignored_in`.
  #[must_use]
  pub fn is_ignored_path(&self, path: &RepoPath) -> bool {
    self.ignore_matcher.is_ignored_in(&self.base_vfs, path)
  }

  fn is_policy_or_waiver_manifest(&self, path: &RepoPath) -> bool {
    let broken_match = matches!(
      &self.policy,
      SessionPolicyState::ManifestError { manifest_path, .. } if manifest_path == path
    );
    broken_match || self.active_config().is_policy_or_waiver_manifest(path)
  }

  const fn active_config(&self) -> &TarskiConfig {
    match &self.policy {
      SessionPolicyState::Ready { config, .. } => config,
      SessionPolicyState::ManifestError { last_known_config, .. } => last_known_config,
    }
  }
}

/// Convert a `tarski_core::Diagnostic` into an LSP diagnostic payload, deriving highlight
/// ranges strictly from `diagnostic.span` (never `diagnostic.edits`).
#[must_use]
pub fn diagnostic_to_lsp(source: Option<&str>, diagnostic: &Diagnostic) -> LspDiagnostic {
  let range = diagnostic.span.and_then(|span| {
    source.map(|text| LspRange {
      start: byte_offset_to_utf16_position(text, span.start()),
      end: byte_offset_to_utf16_position(text, span.end()),
    })
  });
  let fallback_line = u32::try_from(diagnostic.line.saturating_sub(1)).unwrap_or(u32::MAX);
  let fallback_position = LspPosition { line: fallback_line, character: 0 };
  let severity =
    if diagnostic.severity == "warning" { LSP_SEVERITY_WARNING } else { LSP_SEVERITY_ERROR };
  LspDiagnostic {
    range: range.unwrap_or(LspRange { start: fallback_position, end: fallback_position }),
    severity,
    code: diagnostic.rule.clone(),
    source: LSP_DIAGNOSTIC_SOURCE.to_owned(),
    message: diagnostic.message.clone(),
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

/// Check whether a code-action request `query` range intersects `diagnostic_range` (including
/// zero-width line-start diagnostics when the cursor is on that line).
#[must_use]
pub fn ranges_intersect(query: LspRange, diagnostic_range: LspRange) -> bool {
  if diagnostic_range.start == diagnostic_range.end && diagnostic_range.start.character == 0 {
    let diagnostic_line = diagnostic_range.start.line;
    return query.start.line <= diagnostic_line && diagnostic_line <= query.end.line;
  }
  query.start <= diagnostic_range.end && diagnostic_range.start <= query.end
}

/// Convert a UTF-8 byte offset inside `source` into a 0-based UTF-16 `LspPosition`.
#[must_use]
pub fn byte_offset_to_utf16_position(source: &str, byte_offset: usize) -> LspPosition {
  let clamped = source.floor_char_boundary(byte_offset);
  let mut line = 0u32;
  let mut character = 0u32;
  for unicode_char in source[..clamped].chars() {
    if unicode_char == '\n' {
      line = line.saturating_add(1);
      character = 0;
    } else if unicode_char != '\r' {
      let units = u32::try_from(unicode_char.len_utf16()).unwrap_or(1);
      character = character.saturating_add(units);
    }
  }
  LspPosition { line, character }
}

/// Convert a 0-based UTF-16 `LspPosition` back into a clamped UTF-8 byte offset inside `source`.
#[must_use]
pub fn utf16_position_to_byte_offset(source: &str, position: LspPosition) -> usize {
  let mut line = 0u32;
  let mut character = 0u32;
  for (byte_index, unicode_char) in source.char_indices() {
    if line == position.line && character >= position.character {
      return byte_index;
    }
    if unicode_char == '\r'
      && line == position.line
      && source.as_bytes().get(byte_index + 1) == Some(&b'\n')
    {
      return byte_index;
    }
    if unicode_char == '\n' {
      if line == position.line {
        return byte_index;
      }
      line = line.saturating_add(1);
      character = 0;
    } else if unicode_char != '\r' {
      let units = u32::try_from(unicode_char.len_utf16()).unwrap_or(1);
      character = character.saturating_add(units);
    }
  }
  source.len()
}

fn peek_ignore_policy_from_vfs(vfs: &RepoVfs) -> IgnorePolicy {
  vfs
    .read_utf8(&RepoPath::new(DEFAULT_CONFIG_NAME))
    .map_or(IgnorePolicy::RespectGitignore, peek_ignore_policy)
}

fn build_resilient_policy_state(
  base_vfs: &RepoVfs,
  fallback_config: TarskiConfig,
) -> SessionPolicyState {
  match load_config_from_vfs(base_vfs) {
    Ok(config) => match load_waivers_from_vfs(base_vfs, &config.general.waivers_path) {
      Ok(waivers) => SessionPolicyState::Ready { config, waivers },
      Err(TarskiError::Parse { path, .. }) => {
        SessionPolicyState::ManifestError { manifest_path: path, last_known_config: config }
      }
      Err(_) => SessionPolicyState::ManifestError {
        manifest_path: config.general.waivers_path.clone(),
        last_known_config: config,
      },
    },
    Err(TarskiError::Parse { path, .. }) => {
      SessionPolicyState::ManifestError { manifest_path: path, last_known_config: fallback_config }
    }
    Err(_) => SessionPolicyState::ManifestError {
      manifest_path: RepoPath::new(DEFAULT_CONFIG_NAME),
      last_known_config: fallback_config,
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
  for (dir, extension) in &inputs.flat_dir_extensions {
    globs.insert(format!("{dir}/*.{extension}"));
  }
  for pattern in &inputs.workspace_globs {
    globs.insert(pattern.clone());
  }

  let tree_suffix = render_tree_suffix(inputs.tree_filenames, &inputs.tree_extensions);
  if inputs.workspace_wide_trees {
    globs.insert(format!("**/{tree_suffix}"));
  } else {
    for root in &inputs.tree_roots {
      globs.insert(format!("{root}/**/{tree_suffix}"));
    }
    for pattern in &inputs.target_path_globs {
      globs.insert(pattern.clone());
    }
  }
  globs.into_iter().collect()
}

fn render_tree_suffix(filenames: &[&str], extensions: &[&str]) -> String {
  let mut parts = Vec::with_capacity(filenames.len() + extensions.len());
  for &name in filenames {
    parts.push(name.to_owned());
  }
  for &extension in extensions {
    parts.push(format!("*.{extension}"));
  }
  format!("{{{}}}", parts.join(","))
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
