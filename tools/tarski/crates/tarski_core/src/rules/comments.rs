//! Shared comment scanner, banner/`TODO` comment verifier, and test-path classifier.

use crate::config::has_test_suite_dir_segment;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};

const MIN_BANNER_REPEAT: usize = 5;
const BANNER_CHARS: &[char] = &['=', '-', '*', '~', '_'];

#[must_use]
pub fn is_test_like_path(rel: &str) -> bool {
  let wrapped = format!("/{rel}");
  let parent_dir = rel.rsplit_once('/').map_or("", |(dir, _)| dir);
  wrapped.contains("/tests/")
    || wrapped.contains("/testing/")
    || wrapped.ends_with("/testing.rs")
    || wrapped.ends_with("/conftest.py")
    || has_test_suite_dir_segment(parent_dir)
    || is_test_case_filename(rel)
}

#[must_use]
pub(crate) fn is_test_suite_path(rel: &str) -> bool {
  let wrapped = format!("/{rel}");
  if wrapped.ends_with("/testing.rs")
    || (wrapped.contains("/testing/") && !is_test_case_filename(rel))
  {
    return false;
  }
  is_test_like_path(rel)
}

pub(crate) fn is_test_case_filename(rel: &str) -> bool {
  rel.ends_with("_test.rs") || rel.ends_with("_test.ts") || rel.ends_with("_test.py")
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
  let mut idx = 0;
  let mut line = 1;
  while idx < bytes.len() {
    if bytes[idx] == b'\n' {
      line += 1;
      idx += 1;
    } else if bytes[idx..].starts_with(b"//") {
      let start = idx;
      while idx < bytes.len() && bytes[idx] != b'\n' {
        idx += 1;
      }
      let end = if idx > start && bytes[idx - 1] == b'\r' { idx - 1 } else { idx };
      comments.push(SpannedComment {
        line,
        span: ByteSpan::new(start, end),
        text: source[start..idx].to_owned(),
      });
    } else if bytes[idx..].starts_with(b"/*") {
      let start_line = line;
      let (end_idx, next_line) = consume_rust_block_comment(bytes, idx, line);
      comments.push(SpannedComment {
        line: start_line,
        span: ByteSpan::new(idx, end_idx),
        text: source[idx..end_idx].to_owned(),
      });
      idx = end_idx;
      line = next_line;
    } else if let Some(end_raw) = try_consume_raw_string(bytes, idx) {
      line += source[idx..end_raw].matches('\n').count();
      idx = end_raw;
    } else if let Some(end_char) = try_consume_char_or_byte_char_literal(source, bytes, idx) {
      idx = end_char;
    } else if bytes[idx] == b'"' {
      let end_str = consume_double_quoted_string(bytes, idx + 1);
      line += source[idx..end_str].matches('\n').count();
      idx = end_str;
    } else {
      idx += 1;
    }
  }
  comments
}

pub(crate) fn check_comment_text(
  rel: &RepoPath,
  line: usize,
  comment: &str,
  diags: &mut Vec<Diagnostic>,
) {
  check_comment_text_with_span(rel, line, None, comment, diags);
}

pub(crate) fn check_comment_text_with_span(
  rel: &RepoPath,
  line: usize,
  span: Option<ByteSpan>,
  comment: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let stripped = if comment.starts_with('#') {
    comment.trim_start_matches('#').trim()
  } else {
    comment.trim_start_matches("//").trim_start_matches("/*").trim_end_matches("*/").trim()
  };
  if stripped.len() >= MIN_BANNER_REPEAT
    && BANNER_CHARS.iter().any(|&ch| {
      let pat: String = std::iter::repeat_n(ch, MIN_BANNER_REPEAT).collect();
      stripped.contains(&pat)
    })
  {
    let diag =
      Diagnostic::error(rel, line, "comment-hygiene", "ASCII divider banner comment is forbidden.");
    diags.push(match span {
      Some(s) => diag.with_span(s),
      None => diag,
    });
  }
  for marker in ["TODO", "FIXME"] {
    let found = stripped.match_indices(marker).any(|(idx, _)| {
      let before_ok = idx == 0 || !stripped.as_bytes()[idx - 1].is_ascii_alphanumeric();
      let after_idx = idx + marker.len();
      let after_ok =
        after_idx == stripped.len() || matches!(stripped.as_bytes()[after_idx], b':' | b' ' | b'(');
      before_ok && after_ok
    });
    if found {
      let diag = Diagnostic::error(
        rel,
        line,
        "comment-hygiene",
        format!("Untracked `{marker}` comment is forbidden; track items under `docs/plans/`."),
      );
      diags.push(match span {
        Some(s) => diag.with_span(s),
        None => diag,
      });
      break;
    }
  }
}

fn consume_rust_block_comment(bytes: &[u8], start: usize, start_line: usize) -> (usize, usize) {
  let mut idx = start + 2;
  let mut depth = 1usize;
  let mut line = start_line;
  while idx < bytes.len() && depth > 0 {
    if bytes[idx] == b'\n' {
      line += 1;
      idx += 1;
    } else if bytes[idx..].starts_with(b"/*") {
      depth += 1;
      idx += 2;
    } else if bytes[idx..].starts_with(b"*/") {
      depth -= 1;
      idx += 2;
    } else {
      idx += 1;
    }
  }
  (idx, line)
}

fn try_consume_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
  if start > 0 && is_rust_ident_continue(bytes[start - 1]) {
    return None;
  }
  let mut idx = start;
  if matches!(bytes.get(idx), Some(b'b' | b'c')) {
    idx += 1;
  }
  if bytes.get(idx) != Some(&b'r') {
    return None;
  }
  idx += 1;
  let mut hashes = 0usize;
  while bytes.get(idx) == Some(&b'#') {
    hashes += 1;
    idx += 1;
  }
  if bytes.get(idx) != Some(&b'"') {
    return None;
  }
  idx += 1;
  while idx < bytes.len() {
    if bytes[idx] == b'"'
      && idx + hashes < bytes.len()
      && bytes[idx + 1..=idx + hashes].iter().all(|&b| b == b'#')
    {
      return Some(idx + hashes + 1);
    }
    idx += 1;
  }
  Some(bytes.len())
}

fn try_consume_char_or_byte_char_literal(
  source: &str,
  bytes: &[u8],
  start: usize,
) -> Option<usize> {
  let (is_byte, quote_idx) = if bytes.get(start) == Some(&b'b')
    && bytes.get(start + 1) == Some(&b'\'')
    && (start == 0 || !is_rust_ident_continue(bytes[start - 1]))
  {
    (true, start + 1)
  } else if bytes.get(start) == Some(&b'\'') {
    (false, start)
  } else {
    return None;
  };
  let body_start = quote_idx + 1;
  let first = *bytes.get(body_start)?;
  if first == b'\n' || first == b'\'' {
    return None;
  }
  if first == b'\\' {
    let mut idx = (body_start + 2).min(bytes.len());
    while idx < bytes.len() && idx <= body_start + 12 && bytes[idx] != b'\n' {
      if bytes[idx] == b'\'' {
        return Some(idx + 1);
      }
      idx += 1;
    }
    return None;
  }
  if is_byte {
    return (first.is_ascii() && bytes.get(body_start + 1) == Some(&b'\''))
      .then_some(body_start + 2);
  }
  let ch = source.get(body_start..)?.chars().next()?;
  let close_idx = body_start + ch.len_utf8();
  (bytes.get(close_idx) == Some(&b'\'')).then_some(close_idx + 1)
}

const fn is_rust_ident_continue(byte: u8) -> bool {
  byte.is_ascii_alphanumeric() || byte == b'_'
}

fn consume_double_quoted_string(bytes: &[u8], mut idx: usize) -> usize {
  while idx < bytes.len() {
    if bytes[idx] == b'\\' {
      idx = (idx + 2).min(bytes.len());
    } else if bytes[idx] == b'"' {
      return idx + 1;
    } else {
      idx += 1;
    }
  }
  bytes.len()
}

#[cfg(test)]
#[path = "comments_test.rs"]
mod tests;
