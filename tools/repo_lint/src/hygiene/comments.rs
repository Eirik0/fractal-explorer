//! Shared comment scanner, banner/`TODO` comment verifier, and test-path classifier.

use crate::config::{Diagnostic, has_test_suite_dir_segment};

const MIN_BANNER_REPEAT: usize = 5;
const BANNER_CHARS: &[char] = &['=', '-', '*', '~', '_'];

#[must_use]
pub(crate) fn scan_rust_comments(source: &str) -> Vec<(usize, String)> {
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
      comments.push((line, source[start..idx].to_owned()));
    } else if bytes[idx..].starts_with(b"/*") {
      let start_line = line;
      let (end_idx, next_line) = consume_rust_block_comment(bytes, idx, line);
      comments.push((start_line, source[idx..end_idx].to_owned()));
      idx = end_idx;
      line = next_line;
    } else if let Some(end_raw) = try_consume_raw_string(bytes, idx) {
      line += source[idx..end_raw].matches('\n').count();
      idx = end_raw;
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

#[must_use]
pub(crate) fn is_test_like_path(rel: &str) -> bool {
  let wrapped = format!("/{rel}");
  let parent_dir = rel.rsplit_once('/').map_or("", |(dir, _)| dir);
  rel.contains(".test.")
    || wrapped.contains("/tests/")
    || wrapped.ends_with("/conftest.py")
    || has_test_suite_dir_segment(parent_dir)
    || rel.ends_with("_test.rs")
    || rel.ends_with("_test.ts")
    || rel.ends_with("_test.py")
    || rel.contains("test_support.")
    || rel.contains("test.utils.")
}

pub(super) fn check_comment_text(
  rel: &str,
  line: usize,
  comment: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let stripped =
    comment.trim_start_matches("//").trim_start_matches("/*").trim_end_matches("*/").trim();
  if stripped.len() >= MIN_BANNER_REPEAT
    && BANNER_CHARS.iter().any(|&ch| {
      let pat: String = std::iter::repeat_n(ch, MIN_BANNER_REPEAT).collect();
      stripped.contains(&pat)
    })
  {
    diags.push(Diagnostic::error(
      rel,
      line,
      "comment-hygiene",
      "ASCII divider banner comment is forbidden.",
    ));
  }
  for marker in ["TODO", "FIXME"] {
    if let Some(idx) = stripped.find(marker) {
      let before_ok = idx == 0 || !stripped.as_bytes()[idx - 1].is_ascii_alphanumeric();
      let after_idx = idx + marker.len();
      let after_ok =
        after_idx == stripped.len() || matches!(stripped.as_bytes()[after_idx], b':' | b' ' | b'(');
      if before_ok && after_ok {
        diags.push(Diagnostic::error(
          rel,
          line,
          "comment-hygiene",
          format!("Untracked `{marker}` comment is forbidden; track items under `docs/plans/`."),
        ));
        break;
      }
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
  let mut idx = start;
  if bytes.get(idx) == Some(&b'b') {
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
