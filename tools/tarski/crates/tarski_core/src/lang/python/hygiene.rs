//! Python comment-token suppression (`no-suppression`) and banner/`TODO` (`comment-hygiene`)
//! analyzer.

use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_text_size::Ranged;

use super::syntax::{line_and_span, parse_python_315};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::RULE_NO_SUPPRESSION;
use crate::rules::comments::check_comment_text_with_span;

const PYRIGHT_MODE_DIRECTIVES: &[&str] = &["basic", "off", "standard", "strict"];

/// Count `(boundary_decoder_suppressions, unauthorized_suppressions)` across real Python comment
/// tokens in `source`.
#[must_use]
pub fn count_python_suppressions(source: &str, allow_report_any: bool) -> (usize, usize) {
  if !contains_ascii_case_insensitive(source, "noqa")
    && !contains_ascii_case_insensitive(source, "ignore")
    && !contains_ascii_case_insensitive(source, "pyright")
  {
    return (0, 0);
  }
  let parsed = parse_python_315(source);
  let mut boundary_sup = 0usize;
  let mut other_sup = 0usize;
  for token in parsed.tokens() {
    if token.kind() != TokenKind::Comment {
      continue;
    }
    let end = token.range().end().to_usize().min(source.len());
    let start = token.range().start().to_usize().min(end);
    let (is_boundary, is_unauth) =
      classify_comment_suppression(&source[start..end], allow_report_any);
    boundary_sup += usize::from(is_boundary);
    other_sup += usize::from(is_unauth);
  }
  (boundary_sup, other_sup)
}

pub(super) fn check_python_comments_and_suppressions(
  rel: &RepoPath,
  source: &str,
  tokens: &Tokens,
  allow_report_any: bool,
  diags: &mut Vec<Diagnostic>,
) {
  for token in tokens {
    if token.kind() != TokenKind::Comment {
      continue;
    }
    let (line, span) = line_and_span(source, token.range());
    let text = &source[span.start()..span.end()];
    let (_, is_unauthorized) = classify_comment_suppression(text, allow_report_any);
    if is_unauthorized {
      diags.push(
        Diagnostic::error(
          rel,
          line,
          RULE_NO_SUPPRESSION,
          "Naked Python lint/type suppression comment is forbidden.",
        )
        .with_span(span),
      );
    }
    check_comment_text_with_span(rel, line, Some(span), text, diags);
  }
}

fn classify_comment_suppression(comment_text: &str, allow_report_any: bool) -> (bool, bool) {
  let normalized = collapse_ascii_whitespace(comment_text);
  let bytes = normalized.as_bytes();
  let mut has_type_ignore = false;
  let mut has_noqa = false;
  let mut has_pyright_file = false;
  let mut pyright_ignore_count = 0usize;
  let mut all_pyright_ignores_exact_report_any = true;

  for (pos, &byte) in bytes.iter().enumerate() {
    if byte != b'#' || (pos > 0 && !matches!(bytes[pos - 1], b' ' | b'#')) {
      continue;
    }
    let single_hash_boundary = pos == 0 || bytes[pos - 1] == b' ';
    let tail = &normalized[pos + 1..];
    let after_hash = tail.strip_prefix(' ').unwrap_or(tail);

    if matches_type_ignore(after_hash) {
      has_type_ignore = true;
    }
    if matches_noqa(after_hash) {
      has_noqa = true;
    }
    if let Some(after_pyright_colon) = strip_tag_colon(after_hash, "pyright") {
      let segment = after_pyright_colon.split('#').next().unwrap_or("");
      if has_pyright_mode_or_rule_directive(segment) {
        has_pyright_file = true;
      }
      if starts_with_word_ci(segment, "ignore") {
        pyright_ignore_count += 1;
        let seg_end =
          normalized[pos + 1..].find('#').map_or(normalized.len(), |rel_hash| pos + 1 + rel_hash);
        let full_seg = normalized[pos..seg_end].trim();
        if !single_hash_boundary || !is_exact_pyright_report_any(full_seg) {
          all_pyright_ignores_exact_report_any = false;
        }
      }
    }
  }

  let has_pyright_ignore = pyright_ignore_count > 0;
  if allow_report_any
    && has_pyright_ignore
    && !has_pyright_file
    && !has_type_ignore
    && !has_noqa
    && all_pyright_ignores_exact_report_any
  {
    return (true, false);
  }
  (false, has_type_ignore || has_pyright_ignore || has_pyright_file || has_noqa)
}

fn matches_type_ignore(after_hash: &str) -> bool {
  strip_tag_colon(after_hash, "type").is_some_and(|rest| starts_with_word_ci(rest, "ignore"))
}

fn matches_noqa(after_hash: &str) -> bool {
  if matches_noqa_tail(after_hash) {
    return true;
  }
  strip_tag_colon(after_hash, "ruff")
    .or_else(|| strip_tag_colon(after_hash, "flake8"))
    .is_some_and(matches_noqa_tail)
}

fn matches_noqa_tail(s: &str) -> bool {
  let Some(tail) = strip_prefix_ci(s, "noqa") else {
    return false;
  };
  tail.is_empty() || tail.starts_with(':') || tail.starts_with(" #")
}

fn has_pyright_mode_or_rule_directive(segment: &str) -> bool {
  for raw_tok in segment.split(',') {
    let tok = raw_tok.trim();
    if PYRIGHT_MODE_DIRECTIVES.iter().any(|mode| tok.eq_ignore_ascii_case(mode)) {
      return true;
    }
    if let Some((lhs, _)) = tok.split_once('=')
      && strip_prefix_ci(lhs.trim(), "report").is_some()
    {
      return true;
    }
  }
  false
}

fn is_exact_pyright_report_any(segment: &str) -> bool {
  let Some(tail) = segment.strip_prefix("# pyright: ignore") else {
    return false;
  };
  let Some(inner) = tail.trim_start().strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
    return false;
  };
  inner.trim() == "reportAny"
}

fn strip_tag_colon<'a>(s: &'a str, tag: &str) -> Option<&'a str> {
  let after_tag = strip_prefix_ci(s, tag)?;
  let after_opt_space = after_tag.strip_prefix(' ').unwrap_or(after_tag);
  let after_colon = after_opt_space.strip_prefix(':')?;
  Some(after_colon.strip_prefix(' ').unwrap_or(after_colon))
}

fn starts_with_word_ci(s: &str, word: &str) -> bool {
  let Some(rest) = strip_prefix_ci(s, word) else {
    return false;
  };
  rest.as_bytes().first().is_none_or(|&b| !(b.is_ascii_alphanumeric() || b == b'_'))
}

fn strip_prefix_ci<'a>(s: &'a str, prefix_ascii_lower: &str) -> Option<&'a str> {
  let head = s.get(..prefix_ascii_lower.len())?;
  head.eq_ignore_ascii_case(prefix_ascii_lower).then(|| &s[prefix_ascii_lower.len()..])
}

fn contains_ascii_case_insensitive(haystack: &str, needle_ascii_lower: &str) -> bool {
  let n_bytes = needle_ascii_lower.as_bytes();
  if n_bytes.is_empty() {
    return true;
  }
  haystack.as_bytes().windows(n_bytes.len()).any(|win| win.eq_ignore_ascii_case(n_bytes))
}

fn collapse_ascii_whitespace(raw: &str) -> String {
  let mut out = String::with_capacity(raw.len());
  for word in raw.split_whitespace() {
    if !out.is_empty() {
      out.push(' ');
    }
    out.push_str(word);
  }
  out
}

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
