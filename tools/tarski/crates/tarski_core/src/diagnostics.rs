//! Structured lint errors, diagnostics, and deterministic non-overlapping byte-span `TextEdit`
//! engine.

use std::borrow::{Borrow, Cow};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize, Serializer};

pub const MAX_FIX_PASSES: usize = 8;

/// Validation error returned when a raw string cannot form a non-empty, repository-contained
/// `RepoPath`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidRepoPathError {
  raw: String,
  reason: &'static str,
}

impl fmt::Display for InvalidRepoPathError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "invalid RepoPath '{}': {}", self.raw, self.reason)
  }
}

impl std::error::Error for InvalidRepoPathError {}

/// Canonical, non-empty, repository-contained, `O(1)`-cloneable POSIX path (`Arc<str>`).
///
/// Normalized once at construction with `\` converted to `/`, leading `./` and `/` stripped, `//`
/// collapsed, and internal `..` segments resolved without escaping above the repository root.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[serde(try_from = "String")]
pub struct RepoPath(Arc<str>);

impl RepoPath {
  /// Construct a canonical repository-relative POSIX path from a statically valid literal.
  ///
  /// # Panics
  ///
  /// Panics if `raw` normalizes to an empty path or escapes above the repository root via `..`.
  #[must_use]
  pub fn new(raw: &str) -> Self {
    match Self::try_new(raw) {
      Ok(path) => path,
      Err(error) => panic!("{error}"),
    }
  }

  /// Validate and canonicalize `raw` into a non-empty, repository-contained `RepoPath`.
  ///
  /// # Errors
  ///
  /// Returns `InvalidRepoPathError` if `raw` normalizes to an empty path or escapes above the
  /// repository root via `..`.
  pub fn try_new(raw: &str) -> Result<Self, InvalidRepoPathError> {
    if is_canonical_repo_path(raw) {
      Ok(Self(Arc::from(raw)))
    } else {
      try_canonicalize_repo_path(raw).map(|canonical| Self(Arc::from(canonical)))
    }
  }

  #[must_use]
  pub fn as_str(&self) -> &str {
    &self.0
  }

  #[must_use]
  pub fn parent_dir(&self) -> &str {
    posix_parent_dir(&self.0)
  }

  #[must_use]
  pub fn has_extension(&self, expected: &str) -> bool {
    self.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
  }

  #[must_use]
  pub fn extension(&self) -> Option<&str> {
    posix_extension(self.file_name())
  }

  #[must_use]
  pub fn file_stem(&self) -> &str {
    let name = self.file_name();
    match name.rfind('.') {
      Some(dot) if dot > 0 => &name[..dot],
      _ => name,
    }
  }

  #[must_use]
  pub fn file_name(&self) -> &str {
    self.0.rsplit_once('/').map_or(&self.0, |(_, name)| name)
  }

  #[cfg(test)]
  #[must_use]
  pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.0, &other.0)
  }
}

impl AsRef<str> for RepoPath {
  fn as_ref(&self) -> &str {
    &self.0
  }
}

impl AsRef<Path> for RepoPath {
  fn as_ref(&self) -> &Path {
    Path::new(&*self.0)
  }
}

impl Borrow<str> for RepoPath {
  fn borrow(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for RepoPath {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl TryFrom<String> for RepoPath {
  type Error = InvalidRepoPathError;

  fn try_from(raw: String) -> Result<Self, Self::Error> {
    Self::try_new(&raw)
  }
}

impl Serialize for RepoPath {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&self.0)
  }
}

#[derive(Debug)]
pub enum TarskiError {
  Config { message: String },
  Edit { source: EditError },
  Git { message: String },
  Io { path: PathBuf, source: std::io::Error },
  Parse { path: RepoPath, message: String },
}

impl fmt::Display for TarskiError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Config { message } | Self::Git { message } => write!(f, "{message}"),
      Self::Edit { source } => write!(f, "{source}"),
      Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
      Self::Parse { path, message } => write!(f, "{path}: {message}"),
    }
  }
}

impl std::error::Error for TarskiError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::Edit { source } => Some(source),
      Self::Io { source, .. } => Some(source),
      Self::Config { .. } | Self::Git { .. } | Self::Parse { .. } => None,
    }
  }
}

impl From<EditError> for TarskiError {
  fn from(source: EditError) -> Self {
    Self::Edit { source }
  }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EditError {
  InvalidRange { path: RepoPath, start: usize, end: usize },
  InvalidUtf8Boundary { path: RepoPath, offset: usize },
  OutOfBounds { path: RepoPath, offset: usize, len: usize },
  OverlappingEdits { path: RepoPath, first_end: usize, second_start: usize },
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
  pub path: RepoPath,
  pub start: usize,
  pub end: usize,
  pub replacement: String,
}

impl TextEdit {
  #[must_use]
  pub fn new(path: &RepoPath, start: usize, end: usize, replacement: impl Into<String>) -> Self {
    Self { path: path.clone(), start, end, replacement: replacement.into() }
  }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Diagnostic {
  pub file: RepoPath,
  pub line: usize,
  pub rule: String,
  pub severity: String,
  pub message: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub span: Option<ByteSpan>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub edits: Vec<TextEdit>,
  #[serde(skip)]
  pub waiver_target: Option<RepoPath>,
}

impl Diagnostic {
  #[must_use]
  pub fn error(file: &RepoPath, line: usize, rule: &str, message: impl Into<String>) -> Self {
    Self {
      file: file.clone(),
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
  pub fn with_waiver_target(mut self, target: &RepoPath) -> Self {
    self.waiver_target = Some(target.clone());
    self
  }

  #[must_use]
  pub fn waiver_key(&self) -> &RepoPath {
    self.waiver_target.as_ref().unwrap_or(&self.file)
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

/// Select a maximal deterministic batch of valid, non-overlapping `Diagnostic::edits` for `path`
/// in a single convergence pass, skipping duplicate or conflicting batches for subsequent passes.
#[must_use]
pub fn select_non_overlapping_edits(
  source: &str,
  path: &RepoPath,
  diagnostics: &[Diagnostic],
) -> Vec<TextEdit> {
  let mut candidates: Vec<&Diagnostic> = diagnostics
    .iter()
    .filter(|diagnostic| &diagnostic.file == path && !diagnostic.edits.is_empty())
    .collect();
  candidates.sort_by(|a, b| {
    a.line.cmp(&b.line).then_with(|| a.rule.cmp(&b.rule)).then(a.message.cmp(&b.message))
  });

  let mut accepted: Vec<TextEdit> = Vec::new();
  let mut accepted_batches: Vec<Vec<TextEdit>> = Vec::new();

  for diagnostic in candidates {
    if diagnostic
      .edits
      .iter()
      .any(|edit| &edit.path != path || validate_edit_span(source, edit).is_err())
    {
      continue;
    }
    let mut batch = diagnostic.edits.clone();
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

/// Normalize a repository-relative path or directory prefix to POSIX form, preserving trailing `/`.
#[must_use]
pub fn normalize_relative_path(raw: &str) -> String {
  if is_canonical_relative_prefix(raw) {
    return raw.to_owned();
  }
  let keep_trailing_slash = raw.ends_with('/') || raw.ends_with('\\');
  let stack = collect_normalized_segments(raw);
  if stack.is_empty() {
    return String::new();
  }
  let mut out = stack.join("/");
  if keep_trailing_slash {
    out.push('/');
  }
  out
}

/// Borrow `raw` directly when already in canonical repository-relative form, allocating a
/// normalized `String` only on non-canonical input.
#[must_use]
pub(crate) fn canonical_relative_cow(raw: &str) -> Cow<'_, str> {
  if is_canonical_relative_path(raw) {
    Cow::Borrowed(raw)
  } else {
    Cow::Owned(collect_normalized_segments(raw).join("/"))
  }
}

/// Return the POSIX parent directory slice of an already-normalized repository-relative path in
/// `O(1)` without `Path` / `OsStr` conversions or heap allocations.
#[must_use]
pub(crate) fn posix_parent_dir(normalized_path: &str) -> &str {
  normalized_path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// Return the final POSIX/Windows filename component of `path` without allocating.
#[must_use]
pub(crate) fn posix_file_name(path: &str) -> &str {
  let trimmed = path.trim_end_matches(['/', '\\']);
  trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

/// Return the file extension matching `std::path::Path::extension` dotfile semantics (`dot > 0`).
#[must_use]
pub(crate) fn posix_extension(file_name: &str) -> Option<&str> {
  if file_name == ".." {
    return None;
  }
  let dot = file_name.rfind('.')?;
  (dot > 0).then(|| &file_name[dot + 1..])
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

fn find_overlapping_pair(ordered: &[&TextEdit]) -> Option<(RepoPath, usize, usize)> {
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

fn try_canonicalize_repo_path(raw: &str) -> Result<String, InvalidRepoPathError> {
  let mut stack: Vec<&str> = Vec::new();
  for segment in raw.split(['/', '\\']) {
    if segment.is_empty() || segment == "." {
      continue;
    }
    if segment == ".." {
      if stack.pop().is_none() {
        return Err(InvalidRepoPathError {
          raw: raw.to_owned(),
          reason: "escapes above repository root via `..`",
        });
      }
    } else {
      stack.push(segment);
    }
  }
  if stack.is_empty() {
    return Err(InvalidRepoPathError { raw: raw.to_owned(), reason: "path must not be empty" });
  }
  Ok(stack.join("/"))
}

fn is_canonical_relative_prefix(raw: &str) -> bool {
  is_canonical_relative_path(raw)
    || raw.strip_suffix('/').is_some_and(|stem| !stem.is_empty() && is_canonical_repo_path(stem))
}

fn is_canonical_relative_path(raw: &str) -> bool {
  raw.is_empty() || is_canonical_repo_path(raw)
}

fn is_canonical_repo_path(raw: &str) -> bool {
  if raw.is_empty() || raw.contains('\\') || raw.starts_with('/') || raw.ends_with('/') {
    return false;
  }
  raw.split('/').all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn collect_normalized_segments(raw: &str) -> Vec<&str> {
  let mut stack: Vec<&str> = Vec::new();
  for segment in raw.split(['/', '\\']) {
    if segment.is_empty() || segment == "." {
      continue;
    }
    if segment == ".." {
      if stack.last().is_some_and(|&previous| previous != "..") {
        stack.pop();
      } else {
        stack.push("..");
      }
    } else {
      stack.push(segment);
    }
  }
  stack
}

#[cfg(test)]
#[path = "diagnostics_test.rs"]
mod tests;
