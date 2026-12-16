//! Cached `WorkspaceSession`, LSP protocol DTOs, and UTF-8 <-> UTF-16 position codecs over
//! `repo_lint_core`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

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

use crate::uri::path_to_file_uri_with_line;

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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LspDocumentLink {
  pub range: LspRange,
  pub target: String,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub tooltip: Option<String>,
}

/// Combined raw `repo_lint_core::Diagnostic` list (carrying byte-span `edits`) and UTF-16
/// `LspDiagnostic` list for an analyzed open buffer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AnalyzedDocument {
  pub raw_diagnostics: Vec<Diagnostic>,
  pub lsp_diagnostics: Vec<LspDiagnostic>,
}

#[derive(Clone, Debug)]
enum SessionPolicyState {
  Ready { cfg: RepoLintConfig, baseline: BTreeMap<String, BTreeSet<String>> },
  ManifestError { manifest_rel: String, last_known_cfg: RepoLintConfig },
}

/// Cached LSP workspace session holding an `Arc<[u8]>`-backed `RepoVfs` plus pre-parsed
/// `RepoLintConfig` and waiver baseline for `O(single_file)` `didOpen` / `didChange` analysis.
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
      policy: SessionPolicyState::Ready {
        cfg: RepoLintConfig::default(),
        baseline: BTreeMap::new(),
      },
    }
  }

  /// Build a `WorkspaceSession` from `base_vfs`, capturing broken policy or waiver manifests in a
  /// degraded manifest-error state instead of aborting the LSP `initialize` handshake.
  #[must_use]
  pub fn from_vfs_resilient(base_vfs: RepoVfs) -> Self {
    let policy = build_resilient_policy_state(&base_vfs, RepoLintConfig::default());
    Self { base_vfs, policy }
  }

  #[must_use]
  pub const fn base_vfs(&self) -> &RepoVfs {
    &self.base_vfs
  }

  /// Patch an already-tracked file inside `base_vfs` in `O(1)` memory without re-crawling disk,
  /// re-parsing cached policy/waiver manifests only when `rel_path` is itself a policy or waiver
  /// manifest (and returning `false` when `rel_path` is not yet tracked in `base_vfs`).
  pub fn patch_tracked_file(&mut self, rel_path: &str, contents: Vec<u8>) -> bool {
    let norm = normalize_rel_path(rel_path);
    if !self.base_vfs.is_file(&norm) {
      return false;
    }
    let next_vfs = self.base_vfs.with_overlay(&norm, contents);
    if self.is_policy_or_waiver_manifest(&norm) {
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

  /// Derive active repository-relative POSIX file-watcher globs from the current `RepoLintConfig`
  /// and `RepoVfs` so LSP clients never hardcode repository manifest, proof, or dictionary paths.
  #[must_use]
  pub fn watch_globs(&self) -> Vec<String> {
    collect_config_watch_globs(self.active_config(), &self.base_vfs)
  }

  /// Overlay `text` for `rel_path` onto `self.base_vfs` and return both raw `Diagnostic`s (for
  /// Quick Fix `TextEdit` extraction) and UTF-16 `LspDiagnostic`s.
  ///
  /// # Errors
  ///
  /// Returns `LintError` if `rel_path` or an edited policy/waiver manifest fails decoding.
  pub fn analyze_open_document_full(
    &self,
    rel_path: &str,
    text: &str,
  ) -> Result<AnalyzedDocument, LintError> {
    let norm = normalize_rel_path(rel_path);
    let overlaid = self.base_vfs.with_overlay(&norm, text.as_bytes().to_vec());
    let raw_diagnostics = if self.is_policy_or_waiver_manifest(&norm) {
      let live_cfg = match load_config_from_vfs(&overlaid) {
        Ok(cfg) => cfg,
        Err(LintError::Parse { path, message }) => {
          if normalize_rel_path(&path) == norm {
            return Err(LintError::Parse { path, message });
          }
          return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
        }
        Err(err) => return Err(err),
      };
      let live_baseline =
        match load_non_py_baseline_from_vfs(&overlaid, &live_cfg.general.baseline_path) {
          Ok(base) => base,
          Err(LintError::Parse { path, message }) => {
            if normalize_rel_path(&path) == norm {
              return Err(LintError::Parse { path, message });
            }
            return Ok(AnalyzedDocument {
              raw_diagnostics: Vec::new(),
              lsp_diagnostics: Vec::new(),
            });
          }
          Err(err) => return Err(err),
        };
      let diags = repo_lint_core::check_file(&overlaid, &live_cfg, &norm)?;
      filter_file_baseline(diags, &live_baseline)
    } else {
      let SessionPolicyState::Ready { cfg, baseline } = &self.policy else {
        return Ok(AnalyzedDocument { raw_diagnostics: Vec::new(), lsp_diagnostics: Vec::new() });
      };
      let diags = repo_lint_core::check_file(&overlaid, cfg, &norm)?;
      filter_file_baseline(diags, baseline)
    };
    let lsp_diagnostics =
      raw_diagnostics.iter().map(|diag| diagnostic_to_lsp(Some(text), diag)).collect();
    Ok(AnalyzedDocument { raw_diagnostics, lsp_diagnostics })
  }

  /// Converge all auto-fixable `S0` edits for `(rel_path, text)` into a single minimal UTF-16
  /// `LspTextEdit` suitable for `source.fixAll.repo-lint`.
  ///
  /// # Errors
  ///
  /// Returns `LintError` if `rel_path` fails decoding or edit application.
  pub fn compute_fix_all_edit(
    &self,
    rel_path: &str,
    text: &str,
  ) -> Result<Option<LspTextEdit>, LintError> {
    let norm = normalize_rel_path(rel_path);
    let overlaid = self.base_vfs.with_overlay(&norm, text.as_bytes().to_vec());
    let (active_cfg, active_baseline) = if self.is_policy_or_waiver_manifest(&norm) {
      let live_cfg = load_config_from_vfs(&overlaid)?;
      let live_base = load_non_py_baseline_from_vfs(&overlaid, &live_cfg.general.baseline_path)?;
      (live_cfg, live_base)
    } else {
      let SessionPolicyState::Ready { cfg, baseline } = &self.policy else {
        return Ok(None);
      };
      (cfg.clone(), baseline.clone())
    };
    let (fixed_text, _) =
      repo_lint_core::fix_file_in_vfs(&overlaid, &active_cfg, &norm, &active_baseline)?;
    Ok(minimal_diff_text_edit(text, &fixed_text))
  }

  /// Resolve clickable `<id>#<slug>` `proof-ref:` `DocumentLink`s inside `(rel_path, text)`.
  ///
  /// # Errors
  ///
  /// Returns `LintError` if `rel_path` or a proof corpus document fails UTF-8 decoding.
  pub fn resolve_document_links(
    &self,
    repo_root: &Path,
    rel_path: &str,
    text: &str,
  ) -> Result<Vec<LspDocumentLink>, LintError> {
    let norm = normalize_rel_path(rel_path);
    let overlaid = self.base_vfs.with_overlay(&norm, text.as_bytes().to_vec());
    let raw_links =
      repo_lint_core::resolve_proof_links_in_file(&overlaid, self.active_config(), &norm)?;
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

  fn is_policy_or_waiver_manifest(&self, norm_path: &str) -> bool {
    let cfg = self.active_config();
    let broken_match = matches!(
      &self.policy,
      SessionPolicyState::ManifestError { manifest_rel, .. } if manifest_rel == norm_path
    );
    broken_match
      || norm_path == DEFAULT_CONFIG_NAME
      || norm_path == cfg.general.project_manifest_path
      || norm_path == cfg.general.baseline_path
  }

  const fn active_config(&self) -> &RepoLintConfig {
    match &self.policy {
      SessionPolicyState::Ready { cfg, .. } => cfg,
      SessionPolicyState::ManifestError { last_known_cfg, .. } => last_known_cfg,
    }
  }
}

/// Convert a line-only diagnostic (such as `tools.py_repo_lint` findings without byte offsets)
/// into an `LspDiagnostic` spanning the trimmed non-whitespace content of `diag.line`.
#[must_use]
pub fn line_diagnostic_to_lsp(source: &str, diag: &Diagnostic) -> LspDiagnostic {
  if diag.span.is_some() {
    return diagnostic_to_lsp(Some(source), diag);
  }
  let target_idx = diag.line.saturating_sub(1);
  let range = source.split('\n').nth(target_idx).map(|raw_line| {
    let clean = raw_line.strip_suffix('\r').unwrap_or(raw_line);
    let lead_bytes = clean.len() - clean.trim_start().len();
    let trimmed = clean.trim();
    let start_col = utf16_len(&clean[..lead_bytes]);
    let end_col = start_col.saturating_add(utf16_len(trimmed));
    let line_u32 = u32::try_from(target_idx).unwrap_or(u32::MAX);
    LspRange {
      start: LspPosition { line: line_u32, character: start_col },
      end: LspPosition { line: line_u32, character: end_col },
    }
  });
  let mut lsp = diagnostic_to_lsp(Some(source), diag);
  if let Some(resolved) = range {
    lsp.range = resolved;
  }
  lsp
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
  fallback_cfg: RepoLintConfig,
) -> SessionPolicyState {
  match load_config_from_vfs(base_vfs) {
    Ok(cfg) => match load_non_py_baseline_from_vfs(base_vfs, &cfg.general.baseline_path) {
      Ok(baseline) => SessionPolicyState::Ready { cfg, baseline },
      Err(LintError::Parse { path, .. }) => SessionPolicyState::ManifestError {
        manifest_rel: normalize_rel_path(&path),
        last_known_cfg: cfg,
      },
      Err(_) => SessionPolicyState::ManifestError {
        manifest_rel: cfg.general.baseline_path.clone(),
        last_known_cfg: cfg,
      },
    },
    Err(LintError::Parse { path, .. }) => SessionPolicyState::ManifestError {
      manifest_rel: normalize_rel_path(&path),
      last_known_cfg: fallback_cfg,
    },
    Err(_) => SessionPolicyState::ManifestError {
      manifest_rel: DEFAULT_CONFIG_NAME.to_owned(),
      last_known_cfg: fallback_cfg,
    },
  }
}

fn collect_config_watch_globs(cfg: &RepoLintConfig, base_vfs: &RepoVfs) -> Vec<String> {
  const ROOT_PARITY_FILES: &[&str] = &[
    ".clippy.toml",
    ".github/ci.toml",
    ".github/workflows/release.yaml",
    ".oxlintrc.json",
    "Cargo.toml",
    "deny.toml",
    "justfile",
    "mise.toml",
    "rust-toolchain.toml",
  ];

  let mut globs = BTreeSet::new();
  globs.insert(DEFAULT_CONFIG_NAME.to_owned());
  globs.insert("README.md".to_owned());
  globs.insert(".agents/**/*.md".to_owned());
  for &file in ROOT_PARITY_FILES {
    globs.insert(file.to_owned());
  }
  for configured in [
    cfg.general.project_manifest_path.as_str(),
    cfg.general.baseline_path.as_str(),
    cfg.general.agents_md_path.as_str(),
  ] {
    insert_non_empty_rel_glob(&mut globs, configured);
  }
  globs.insert(format!("{}/**/*.md", cfg.proofs.normalized_dir()));

  for pkg in &cfg.topology.zero_dep_npm_packages {
    if let Some(manifest_glob) = normalize_package_json_glob(pkg) {
      globs.insert(manifest_glob);
    }
  }
  for tsconfig in &cfg.topology.production_tsconfigs {
    insert_non_empty_rel_glob(&mut globs, tsconfig);
  }
  for threshold in &cfg.thresholds {
    insert_non_empty_rel_glob(&mut globs, &threshold.file);
  }
  for contract in &cfg.contracts {
    insert_non_empty_rel_glob(&mut globs, &contract.output);
    for source in &contract.sources {
      insert_non_empty_rel_glob(&mut globs, source);
    }
  }

  for file in base_vfs.files() {
    if Path::new(file).extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")) {
      if let Some((dir, _)) = file.rsplit_once('/') {
        globs.insert(format!("{dir}/*.txt"));
      } else {
        globs.insert("*.txt".to_owned());
      }
    }
  }

  collect_target_and_tree_watch_globs(cfg, &mut globs);
  globs.into_iter().collect()
}

fn normalize_package_json_glob(raw: &str) -> Option<String> {
  let norm = normalize_rel_path(raw);
  let trimmed = norm.trim_matches('/');
  if trimmed.is_empty() {
    return None;
  }
  if trimmed == "." || trimmed == "package.json" {
    return Some("package.json".to_owned());
  }
  if trimmed.ends_with("/package.json") {
    return Some(trimmed.to_owned());
  }
  Some(format!("{trimmed}/package.json"))
}

fn collect_target_and_tree_watch_globs(cfg: &RepoLintConfig, globs: &mut BTreeSet<String>) {
  const WATCHED_TREE_SUFFIX: &str = "{Cargo.toml,package.json,tsconfig*.json,*.css,*.html,*.json,*.md,*.py,*.rs,*.toml,*.ts,*.txt,*.yaml,*.yml}";

  if cfg.targets.is_empty() {
    globs.insert(format!("**/{WATCHED_TREE_SUFFIX}"));
    return;
  }

  let mut workspace_wide = false;
  let mut tree_roots = BTreeSet::new();
  for root in &cfg.topology.checked_dir_roots {
    let trimmed = normalize_rel_path(root);
    let clean = trimmed.trim_matches('/');
    if !clean.is_empty() {
      tree_roots.insert(clean.to_owned());
    }
  }
  for target in &cfg.targets {
    if let Some(manifest) = &target.cargo_manifest {
      insert_non_empty_rel_glob(globs, manifest);
    }
    for pat in &target.paths {
      let norm = normalize_rel_path(pat);
      let trimmed = norm.trim_matches('/');
      if trimmed.is_empty() || trimmed == ".*" {
        continue;
      }
      if matches!(trimmed, "**" | "**/*") {
        workspace_wide = true;
      } else if let Some(prefix) = trimmed.strip_suffix("/**") {
        if !prefix.is_empty() {
          tree_roots.insert(prefix.to_owned());
        }
      } else {
        globs.insert(trimmed.to_owned());
      }
    }
  }

  if workspace_wide {
    globs.insert(format!("**/{WATCHED_TREE_SUFFIX}"));
    return;
  }

  for root in &tree_roots {
    let covered_by_ancestor = tree_roots.iter().any(|ancestor| {
      ancestor.len() < root.len()
        && root.starts_with(ancestor.as_str())
        && root.as_bytes().get(ancestor.len()) == Some(&b'/')
    });
    if !covered_by_ancestor {
      globs.insert(format!("{root}/**/{WATCHED_TREE_SUFFIX}"));
    }
  }
}

fn insert_non_empty_rel_glob(globs: &mut BTreeSet<String>, raw: &str) {
  let norm = normalize_rel_path(raw);
  let trimmed = norm.trim_matches('/');
  if !trimmed.is_empty() {
    globs.insert(trimmed.to_owned());
  }
}

fn utf16_len(text: &str) -> u32 {
  text.chars().fold(0u32, |acc, ch| acc.saturating_add(u32::try_from(ch.len_utf16()).unwrap_or(1)))
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
