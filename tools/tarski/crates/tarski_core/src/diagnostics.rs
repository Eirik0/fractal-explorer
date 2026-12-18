//! Structured lint errors, diagnostics, and deterministic non-overlapping byte-span `TextEdit`
//! engine.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const MAX_FIX_PASSES: usize = 8;

#[derive(Debug)]
pub enum LintError {
  Config { message: String },
  Edit { source: EditError },
  Git { message: String },
  Io { path: PathBuf, source: std::io::Error },
  Parse { path: String, message: String },
}

impl fmt::Display for LintError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Config { message } | Self::Git { message } => write!(f, "{message}"),
      Self::Edit { source } => write!(f, "{source}"),
      Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
      Self::Parse { path, message } => write!(f, "{path}: {message}"),
    }
  }
}

impl std::error::Error for LintError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::Edit { source } => Some(source),
      Self::Io { source, .. } => Some(source),
      Self::Config { .. } | Self::Git { .. } | Self::Parse { .. } => None,
    }
  }
}

impl From<EditError> for LintError {
  fn from(source: EditError) -> Self {
    Self::Edit { source }
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EditError {
  InvalidRange { path: String, start: usize, end: usize },
  InvalidUtf8Boundary { path: String, offset: usize },
  OutOfBounds { path: String, offset: usize, len: usize },
  OverlappingEdits { path: String, first_end: usize, second_start: usize },
}

impl fmt::Display for EditError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidRange { path, start, end } => {
        write!(f, "{path}: invalid edit range {start}..{end} (start > end)")
      }
      Self::InvalidUtf8Boundary { path, offset } => {
        write!(f, "{path}: edit offset {offset} is not on a UTF-8 char boundary")
      }
      Self::OutOfBounds { path, offset, len } => {
        write!(f, "{path}: edit offset {offset} exceeds file length {len}")
      }
      Self::OverlappingEdits { path, first_end, second_start } => {
        write!(
          f,
          "{path}: overlapping text edits (previous end {first_end} overlaps next start {second_start})"
        )
      }
    }
  }
}

impl std::error::Error for EditError {}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "RawByteSpan")]
pub struct ByteSpan {
  start: usize,
  end: usize,
}

impl ByteSpan {
  /// Construct a half-open UTF-8 byte span `start..end` (`start <= end`).
  ///
  /// # Panics
  ///
  /// Panics if `start > end`.
  #[must_use]
  pub const fn new(start: usize, end: usize) -> Self {
    assert!(start <= end, "byte span start must not exceed end");
    Self { start, end }
  }

  #[must_use]
  pub const fn start(self) -> usize {
    self.start
  }

  #[must_use]
  pub const fn end(self) -> usize {
    self.end
  }
}

#[derive(Deserialize)]
struct RawByteSpan {
  start: usize,
  end: usize,
}

#[derive(Debug)]
struct InvalidByteSpanError {
  start: usize,
  end: usize,
}

impl fmt::Display for InvalidByteSpanError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "invalid ByteSpan {}..{} (start > end)", self.start, self.end)
  }
}

impl std::error::Error for InvalidByteSpanError {}

impl TryFrom<RawByteSpan> for ByteSpan {
  type Error = InvalidByteSpanError;

  fn try_from(raw: RawByteSpan) -> Result<Self, Self::Error> {
    if raw.start > raw.end {
      return Err(InvalidByteSpanError { start: raw.start, end: raw.end });
    }
    Ok(Self { start: raw.start, end: raw.end })
  }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct TextEdit {
  pub path: String,
  pub start: usize,
  pub end: usize,
  pub replacement: String,
}

impl TextEdit {
  #[must_use]
  pub fn new(
    path: impl Into<String>,
    start: usize,
    end: usize,
    replacement: impl Into<String>,
  ) -> Self {
    Self { path: normalize_rel_path(&path.into()), start, end, replacement: replacement.into() }
  }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Diagnostic {
  pub file: String,
  pub line: usize,
  pub rule: String,
  pub severity: String,
  pub message: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub span: Option<ByteSpan>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub edits: Vec<TextEdit>,
  #[serde(skip)]
  pub waiver_target: Option<String>,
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
      span: None,
      edits: Vec::new(),
      waiver_target: None,
    }
  }

  #[must_use]
  pub const fn with_span(mut self, span: ByteSpan) -> Self {
    self.span = Some(span);
    self
  }

  #[must_use]
  pub fn with_edit(mut self, edit: TextEdit) -> Self {
    self.edits.push(edit);
    self
  }

  #[must_use]
  pub fn with_edits(mut self, edits: Vec<TextEdit>) -> Self {
    self.edits.extend(edits);
    self
  }

  #[must_use]
  pub fn with_waiver_target(mut self, target: impl Into<String>) -> Self {
    self.waiver_target = Some(normalize_rel_path(&target.into()));
    self
  }

  #[must_use]
  pub fn waiver_key(&self) -> &str {
    self.waiver_target.as_deref().unwrap_or(&self.file)
  }
}

/// Apply a set of non-overlapping byte-span edits to `source` in deterministic ascending order.
///
/// # Errors
///
/// Returns `EditError` when any edit span is reversed, out of bounds, off a UTF-8 boundary, or
/// overlaps another edit.
pub fn apply_text_edits(source: &str, edits: &[TextEdit]) -> Result<String, EditError> {
  if edits.is_empty() {
    return Ok(source.to_owned());
  }

  let mut ordered: Vec<&TextEdit> = edits.iter().collect();
  for edit in &ordered {
    validate_edit_span(source, edit)?;
  }
  ordered.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));

  if let Some((path, first_end, second_start)) = find_overlapping_pair(&ordered) {
    return Err(EditError::OverlappingEdits { path, first_end, second_start });
  }

  let mut out = String::with_capacity(source.len());
  let mut cursor = 0usize;
  for edit in ordered {
    out.push_str(&source[cursor..edit.start]);
    out.push_str(&edit.replacement);
    cursor = edit.end;
  }
  out.push_str(&source[cursor..]);
  Ok(out)
}

/// Select a maximal deterministic batch of valid, non-overlapping `Diagnostic::edits` for `file`
/// in a single convergence pass, skipping duplicate or conflicting batches for subsequent passes.
#[must_use]
pub fn select_non_overlapping_edits(
  source: &str,
  file: &str,
  diags: &[Diagnostic],
) -> Vec<TextEdit> {
  let norm_file = normalize_rel_path(file);
  let mut candidates: Vec<&Diagnostic> =
    diags.iter().filter(|d| d.file == norm_file && !d.edits.is_empty()).collect();
  candidates.sort_by(|a, b| {
    a.line.cmp(&b.line).then_with(|| a.rule.cmp(&b.rule)).then(a.message.cmp(&b.message))
  });

  let mut accepted: Vec<TextEdit> = Vec::new();
  let mut accepted_batches: Vec<Vec<TextEdit>> = Vec::new();

  for diag in candidates {
    if diag.edits.iter().any(|edit| {
      normalize_rel_path(&edit.path) != norm_file || validate_edit_span(source, edit).is_err()
    }) {
      continue;
    }
    let mut batch = diag.edits.clone();
    batch.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));
    let batch_refs: Vec<&TextEdit> = batch.iter().collect();
    if find_overlapping_pair(&batch_refs).is_some() || accepted_batches.contains(&batch) {
      continue;
    }

    let mut combined: Vec<&TextEdit> = accepted.iter().chain(batch.iter()).collect();
    combined.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));
    if find_overlapping_pair(&combined).is_none() {
      accepted.extend(batch.iter().cloned());
      accepted_batches.push(batch);
    }
  }

  accepted.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.end.cmp(&b.end)));
  accepted
}

/// Group text edits deterministically by normalized repository-relative path.
#[must_use]
pub fn group_edits_by_path(edits: &[TextEdit]) -> BTreeMap<String, Vec<TextEdit>> {
  let mut grouped: BTreeMap<String, Vec<TextEdit>> = BTreeMap::new();
  for edit in edits {
    grouped.entry(normalize_rel_path(&edit.path)).or_default().push(edit.clone());
  }
  grouped
}

/// Normalize a repository-relative path to clean POSIX forward-slash form.
#[must_use]
pub fn normalize_rel_path(raw: &str) -> String {
  let replaced = raw.replace('\\', "/");
  let trimmed = replaced.strip_prefix("./").unwrap_or(&replaced);
  trimmed.trim_start_matches('/').to_owned()
}

fn validate_edit_span(source: &str, edit: &TextEdit) -> Result<(), EditError> {
  if edit.start > edit.end {
    return Err(EditError::InvalidRange {
      path: edit.path.clone(),
      start: edit.start,
      end: edit.end,
    });
  }
  if edit.end > source.len() {
    return Err(EditError::OutOfBounds {
      path: edit.path.clone(),
      offset: edit.end,
      len: source.len(),
    });
  }
  if !source.is_char_boundary(edit.start) {
    return Err(EditError::InvalidUtf8Boundary { path: edit.path.clone(), offset: edit.start });
  }
  if !source.is_char_boundary(edit.end) {
    return Err(EditError::InvalidUtf8Boundary { path: edit.path.clone(), offset: edit.end });
  }
  Ok(())
}

fn find_overlapping_pair(ordered: &[&TextEdit]) -> Option<(String, usize, usize)> {
  for pair in ordered.windows(2) {
    let first = pair[0];
    let second = pair[1];
    let same_point_insert =
      first.start == first.end && second.start == second.end && first.start == second.start;
    if first.end > second.start || same_point_insert {
      return Some((second.path.clone(), first.end, second.start));
    }
  }
  None
}

#[cfg(test)]
#[path = "diagnostics_test.rs"]
mod tests;
