//! Single-tier `identifier-subword` diagnostic engine with zero-clone per-path policy lookup
//! views backed by pre-tokenized `NamingConfig` rules.

use std::collections::BTreeMap;

use crate::config::{
  NamingConfig,
  ReplacementHints,
  glob_matches,
  mask_allowed_compounds,
  tokenize_subwords,
};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};

const RULE_IDENTIFIER_SUBWORD: &str = "identifier-subword";

/// Pre-resolved per-file subword naming policy combining root `[naming]` and matching
/// `[[naming.scoped]]` rules.
pub(crate) struct CompiledNamingPolicy<'a> {
  path: &'a RepoPath,
  root_banned: &'a BTreeMap<String, ReplacementHints>,
  scoped_overlay: BTreeMap<&'a str, &'a ReplacementHints>,
  allowed_compounds: &'a [Vec<String>],
}

impl<'a> CompiledNamingPolicy<'a> {
  /// Build a compiled naming policy for `path`, returning `None` when no subword bans apply.
  #[must_use]
  pub(crate) fn for_path(naming: &'a NamingConfig, path: &'a RepoPath) -> Option<Self> {
    if naming.is_empty() {
      return None;
    }
    let raw_path = path.as_str();
    let mut scoped_overlay: BTreeMap<&str, &ReplacementHints> = BTreeMap::new();
    for rule in &naming.scoped {
      let matched = rule.paths.iter().any(|pattern| glob_matches(pattern, raw_path))
        && !rule.exclude_paths.iter().any(|pattern| glob_matches(pattern, raw_path));
      if matched {
        for (subword, hints) in &rule.banned_subwords {
          scoped_overlay.insert(subword.as_str(), hints);
        }
      }
    }
    if naming.banned_subwords.is_empty() && scoped_overlay.is_empty() {
      return None;
    }
    Some(Self {
      path,
      root_banned: &naming.banned_subwords,
      scoped_overlay,
      allowed_compounds: &naming.allowed_compounds,
    })
  }

  /// Check `identifier` against `allowed_compounds` and effective `banned_subwords`, emitting one
  /// diagnostic per offending unmasked subword occurrence.
  pub(crate) fn check_identifier(
    &self,
    line: usize,
    span: Option<ByteSpan>,
    identifier: &str,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let tokens = tokenize_subwords(identifier);
    let target = DiagnosticTarget { file: self.path, line, span, waiver_target: None };
    self.check_tokens(&target, identifier, &tokens, diagnostics);
  }

  /// Check a `snake_case`, `kebab-case`, or dot-separated path segment (directory name or non-code
  /// file stem) against `allowed_compounds` and effective `banned_subwords`.
  pub(crate) fn check_path_segment(
    &self,
    report_file: &RepoPath,
    waiver_target: Option<&RepoPath>,
    segment: &str,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let normalized = segment.replace(['-', '.'], "_");
    let tokens = tokenize_subwords(&normalized);
    let target = DiagnosticTarget { file: report_file, line: 1, span: None, waiver_target };
    self.check_tokens(&target, segment, &tokens, diagnostics);
  }

  fn check_tokens(
    &self,
    target: &DiagnosticTarget<'_>,
    raw_label: &str,
    tokens: &[String],
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    if tokens.is_empty() {
      return;
    }
    let masked = mask_allowed_compounds(tokens, self.allowed_compounds);
    for (i, token) in tokens.iter().enumerate() {
      if !masked[i]
        && let Some(hints) = self.lookup(token)
      {
        let mut diagnostic = Diagnostic::error(
          target.file,
          target.line,
          RULE_IDENTIFIER_SUBWORD,
          format!(
            "Subword '{token}' in '{raw_label}' is banned; use {}.",
            hints.format_alternatives()
          ),
        );
        if let Some(byte_span) = target.span {
          diagnostic = diagnostic.with_span(byte_span);
        }
        if let Some(waiver_path) = target.waiver_target {
          diagnostic = diagnostic.with_waiver_target(waiver_path);
        }
        diagnostics.push(diagnostic);
      }
    }
  }

  #[must_use]
  fn lookup(&self, subword: &str) -> Option<&'a ReplacementHints> {
    self.scoped_overlay.get(subword).copied().or_else(|| self.root_banned.get(subword))
  }
}

struct DiagnosticTarget<'a> {
  file: &'a RepoPath,
  line: usize,
  span: Option<ByteSpan>,
  waiver_target: Option<&'a RepoPath>,
}

#[cfg(test)]
#[path = "naming_test.rs"]
mod tests;
