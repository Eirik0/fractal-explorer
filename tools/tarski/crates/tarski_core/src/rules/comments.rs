//! Shared comment scanner, banner/`TODO` comment verifier, and test-path classifier.

use crate::config::has_test_suite_dir_segment;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};

const MIN_BANNER_REPEAT: usize = 5;
const BANNER_CHARS: &[char] = &['=', '-', '*', '~', '_'];

#[must_use]
pub fn is_test_like_path(path: &str) -> bool {
  let wrapped = format!("/{path}");
  let parent_dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
  wrapped.contains("/tests/")
    || wrapped.contains("/testing/")
    || wrapped.ends_with("/testing.rs")
    || wrapped.ends_with("/conftest.py")
    || has_test_suite_dir_segment(parent_dir)
    || is_test_case_filename(path)
}

#[must_use]
pub(crate) fn is_test_suite_path(path: &str) -> bool {
  let wrapped = format!("/{path}");
  if wrapped.ends_with("/testing.rs")
    || (wrapped.contains("/testing/") && !is_test_case_filename(path))
  {
    return false;
  }
  is_test_like_path(path)
}

pub(crate) fn is_test_case_filename(path: &str) -> bool {
  path.ends_with("_test.rs") || path.ends_with("_test.ts") || path.ends_with("_test.py")
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SpannedComment {
  pub(crate) line: usize,
  pub(crate) span: ByteSpan,
  pub(crate) text: String,
}

#[must_use]
pub(crate) fn scan_rust_comment_spans(source: &str) -> Vec<SpannedComment> {
  let bytes = source.as_bytes();
  let mut comments = Vec::new();
  let mut index = 0;
  let mut line = 1;
  while index < bytes.len() {
    if bytes[index] == b'\n' {
      line += 1;
      index += 1;
    } else if bytes[index..].starts_with(b"//") {
      let start = index;
      while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
      }
      let end = if index > start && bytes[index - 1] == b'\r' { index - 1 } else { index };
      comments.push(SpannedComment {
        line,
        span: ByteSpan::new(start, end),
        text: source[start..index].to_owned(),
      });
    } else if bytes[index..].starts_with(b"/*") {
      let start_line = line;
      let (end_index, next_line) = consume_rust_block_comment(bytes, index, line);
      comments.push(SpannedComment {
        line: start_line,
        span: ByteSpan::new(index, end_index),
        text: source[index..end_index].to_owned(),
      });
      index = end_index;
      line = next_line;
    } else if let Some(end_raw) = try_consume_raw_string(bytes, index) {
      line += source[index..end_raw].matches('\n').count();
      index = end_raw;
    } else if let Some(end_char) = try_consume_char_or_byte_char_literal(source, bytes, index) {
      index = end_char;
    } else if bytes[index] == b'"' {
      let end_str = consume_double_quoted_string(bytes, index + 1);
      line += source[index..end_str].matches('\n').count();
      index = end_str;
    } else {
      index += 1;
    }
  }
  comments
}

pub(crate) fn check_comment_text(
  path: &RepoPath,
  line: usize,
  comment: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_comment_text_with_span(path, line, None, comment, diagnostics);
}

pub(crate) fn check_comment_text_with_span(
  path: &RepoPath,
  line: usize,
  span: Option<ByteSpan>,
  comment: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let stripped = if comment.starts_with('#') {
    comment.trim_start_matches('#').trim()
  } else {
    comment.trim_start_matches("//").trim_start_matches("/*").trim_end_matches("*/").trim()
  };
  if stripped.len() >= MIN_BANNER_REPEAT
    && BANNER_CHARS.iter().any(|&character| {
      let pattern: String = std::iter::repeat_n(character, MIN_BANNER_REPEAT).collect();
      stripped.contains(&pattern)
    })
  {
    let diagnostic = Diagnostic::error(
      path,
      line,
      "comment-hygiene",
      "ASCII divider banner comment is forbidden.",
    );
    diagnostics.push(match span {
      Some(s) => diagnostic.with_span(s),
      None => diagnostic,
    });
  }
  for marker in ["TODO", "FIXME"] {
    let found = stripped.match_indices(marker).any(|(index, _)| {
      let before_ok = index == 0 || !stripped.as_bytes()[index - 1].is_ascii_alphanumeric();
      let after_index = index + marker.len();
      let after_ok = after_index == stripped.len()
        || matches!(stripped.as_bytes()[after_index], b':' | b' ' | b'(');
      before_ok && after_ok
    });
    if found {
      let diagnostic = Diagnostic::error(
        path,
        line,
        "comment-hygiene",
        format!("Untracked `{marker}` comment is forbidden; track items under `docs/plans/`."),
      );
      diagnostics.push(match span {
        Some(s) => diagnostic.with_span(s),
        None => diagnostic,
      });
      break;
    }
  }
}

fn consume_rust_block_comment(bytes: &[u8], start: usize, start_line: usize) -> (usize, usize) {
  let mut index = start + 2;
  let mut depth = 1usize;
  let mut line = start_line;
  while index < bytes.len() && depth > 0 {
    if bytes[index] == b'\n' {
      line += 1;
      index += 1;
    } else if bytes[index..].starts_with(b"/*") {
      depth += 1;
      index += 2;
    } else if bytes[index..].starts_with(b"*/") {
      depth -= 1;
      index += 2;
    } else {
      index += 1;
    }
  }
  (index, line)
}

fn try_consume_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
  if start > 0 && is_rust_identifier_continue(bytes[start - 1]) {
    return None;
  }
  let mut index = start;
  if matches!(bytes.get(index), Some(b'b' | b'c')) {
    index += 1;
  }
  if bytes.get(index) != Some(&b'r') {
    return None;
  }
  index += 1;
  let mut hashes = 0usize;
  while bytes.get(index) == Some(&b'#') {
    hashes += 1;
    index += 1;
  }
  if bytes.get(index) != Some(&b'"') {
    return None;
  }
  index += 1;
  while index < bytes.len() {
    if bytes[index] == b'"'
      && index + hashes < bytes.len()
      && bytes[index + 1..=index + hashes].iter().all(|&b| b == b'#')
    {
      return Some(index + hashes + 1);
    }
    index += 1;
  }
  Some(bytes.len())
}

fn try_consume_char_or_byte_char_literal(
  source: &str,
  bytes: &[u8],
  start: usize,
) -> Option<usize> {
  let (is_byte, quote_index) = if bytes.get(start) == Some(&b'b')
    && bytes.get(start + 1) == Some(&b'\'')
    && (start == 0 || !is_rust_identifier_continue(bytes[start - 1]))
  {
    (true, start + 1)
  } else if bytes.get(start) == Some(&b'\'') {
    (false, start)
  } else {
    return None;
  };
  let body_start = quote_index + 1;
  let first = *bytes.get(body_start)?;
  if first == b'\n' || first == b'\'' {
    return None;
  }
  if first == b'\\' {
    let mut index = (body_start + 2).min(bytes.len());
    while index < bytes.len() && index <= body_start + 12 && bytes[index] != b'\n' {
      if bytes[index] == b'\'' {
        return Some(index + 1);
      }
      index += 1;
    }
    return None;
  }
  if is_byte {
    return (first.is_ascii() && bytes.get(body_start + 1) == Some(&b'\''))
      .then_some(body_start + 2);
  }
  let character = source.get(body_start..)?.chars().next()?;
  let close_index = body_start + character.len_utf8();
  (bytes.get(close_index) == Some(&b'\'')).then_some(close_index + 1)
}

const fn is_rust_identifier_continue(byte: u8) -> bool {
  byte.is_ascii_alphanumeric() || byte == b'_'
}

fn consume_double_quoted_string(bytes: &[u8], mut index: usize) -> usize {
  while index < bytes.len() {
    if bytes[index] == b'\\' {
      index = (index + 2).min(bytes.len());
    } else if bytes[index] == b'"' {
      return index + 1;
    } else {
      index += 1;
    }
  }
  bytes.len()
}

#[cfg(test)]
#[path = "comments_test.rs"]
mod tests;
