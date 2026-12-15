//! Structured lint errors, diagnostics, and repository-relative path normalization.

use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug)]
pub enum LintError {
  Config { message: String },
  Git { message: String },
  Io { path: PathBuf, source: std::io::Error },
  Parse { path: String, message: String },
}

impl fmt::Display for LintError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Config { message } | Self::Git { message } => write!(f, "{message}"),
      Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
      Self::Parse { path, message } => write!(f, "{path}: {message}"),
    }
  }
}

impl std::error::Error for LintError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::Io { source, .. } => Some(source),
      Self::Config { .. } | Self::Git { .. } | Self::Parse { .. } => None,
    }
  }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Diagnostic {
  pub file: String,
  pub line: usize,
  pub rule: String,
  pub severity: String,
  pub message: String,
}

impl Diagnostic {
  #[must_use]
  pub fn error(
    file: impl Into<String>,
    line: usize,
    rule: &str,
    message: impl Into<String>,
  ) -> Self {
    Self {
      file: normalize_rel_path(&file.into()),
      line: line.max(1),
      rule: rule.to_owned(),
      severity: "error".to_owned(),
      message: message.into(),
    }
  }
}

/// Normalize a repository-relative path to clean POSIX forward-slash form.
#[must_use]
pub fn normalize_rel_path(raw: &str) -> String {
  let replaced = raw.replace('\\', "/");
  let trimmed = replaced.strip_prefix("./").unwrap_or(&replaced);
  trimmed.trim_start_matches('/').to_owned()
}

#[cfg(test)]
#[path = "diagnostics_test.rs"]
mod tests;
