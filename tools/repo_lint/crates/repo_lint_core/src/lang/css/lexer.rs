//! Zero-dependency CSS Syntax Level 3 tokenizer preserving UTF-8 byte spans.

use crate::diagnostics::ByteSpan;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum CssTokenKind {
  AtKeyword(String),
  Colon,
  Comma,
  Delim(char),
  Dimension { number: String, unit: String },
  Function(String),
  Hash(String),
  Ident(String),
  LBrace,
  LBracket,
  LParen,
  Number(String),
  Percentage(String),
  RBrace,
  RBracket,
  RParen,
  Semicolon,
  StringLit,
  Whitespace,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CssToken {
  pub(super) kind: CssTokenKind,
  pub(super) span: ByteSpan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CssSyntaxError {
  pub(super) span: ByteSpan,
  pub(super) message: String,
}

/// Tokenize CSS source text into spanned tokens, skipping comments and recording lexical errors.
#[must_use]
pub(super) fn tokenize_css(source: &str, errors: &mut Vec<CssSyntaxError>) -> Vec<CssToken> {
  let bytes = source.as_bytes();
  let mut tokens = Vec::new();
  let mut idx = 0usize;

  while idx < bytes.len() {
    let ch = bytes[idx];
    if ch.is_ascii_whitespace() {
      let start = idx;
      while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
      }
      tokens.push(CssToken { kind: CssTokenKind::Whitespace, span: ByteSpan::new(start, idx) });
    } else if ch == b'/' && bytes.get(idx + 1) == Some(&b'*') {
      idx = skip_comment(source, idx, errors);
    } else if ch == b'"' || ch == b'\'' {
      let start = idx;
      idx = scan_string(source, idx, ch, errors);
      tokens.push(CssToken { kind: CssTokenKind::StringLit, span: ByteSpan::new(start, idx) });
    } else if ch == b'@' {
      let start = idx;
      let next = idx + 1;
      if is_ident_start(source, next) {
        let (name, end) = scan_ident(source, next);
        idx = end;
        tokens
          .push(CssToken { kind: CssTokenKind::AtKeyword(name), span: ByteSpan::new(start, end) });
      } else {
        idx += 1;
        tokens.push(CssToken { kind: CssTokenKind::Delim('@'), span: ByteSpan::new(start, idx) });
      }
    } else if ch == b'#' {
      let start = idx;
      let next = idx + 1;
      if is_ident_char_at(source, next) {
        let (name, end) = scan_ident(source, next);
        idx = end;
        tokens.push(CssToken { kind: CssTokenKind::Hash(name), span: ByteSpan::new(start, end) });
      } else {
        idx += 1;
        tokens.push(CssToken { kind: CssTokenKind::Delim('#'), span: ByteSpan::new(start, idx) });
      }
    } else if is_number_start(bytes, idx) {
      let (tok, end) = scan_numeric_token(source, idx);
      idx = end;
      tokens.push(tok);
    } else if is_ident_start(source, idx) {
      let start = idx;
      let (name, end) = scan_ident(source, idx);
      if bytes.get(end) == Some(&b'(') {
        idx = end + 1;
        tokens
          .push(CssToken { kind: CssTokenKind::Function(name), span: ByteSpan::new(start, idx) });
      } else {
        idx = end;
        tokens.push(CssToken { kind: CssTokenKind::Ident(name), span: ByteSpan::new(start, end) });
      }
    } else {
      let (tok, end) = scan_punctuation_token(source, idx);
      idx = end;
      tokens.push(tok);
    }
  }
  tokens
}

fn skip_comment(source: &str, start: usize, errors: &mut Vec<CssSyntaxError>) -> usize {
  let bytes = source.as_bytes();
  let mut idx = start + 2;
  while idx + 1 < bytes.len() {
    if bytes[idx] == b'*' && bytes[idx + 1] == b'/' {
      return idx + 2;
    }
    idx += 1;
  }
  errors.push(CssSyntaxError {
    span: ByteSpan::new(start, source.len()),
    message: "Unclosed `/*` CSS comment.".to_owned(),
  });
  source.len()
}

fn scan_string(source: &str, start: usize, quote: u8, errors: &mut Vec<CssSyntaxError>) -> usize {
  let bytes = source.as_bytes();
  let mut idx = start + 1;
  while idx < bytes.len() {
    if bytes[idx] == b'\\' {
      idx += 1;
      if let Some(ch) = source[idx..].chars().next() {
        idx += ch.len_utf8();
      }
      continue;
    }
    if bytes[idx] == quote {
      return idx + 1;
    }
    if bytes[idx] == b'\n' {
      errors.push(CssSyntaxError {
        span: ByteSpan::new(start, idx),
        message: "Unclosed CSS string literal.".to_owned(),
      });
      return idx;
    }
    let ch = source[idx..].chars().next().unwrap_or(' ');
    idx += ch.len_utf8();
  }
  errors.push(CssSyntaxError {
    span: ByteSpan::new(start, source.len()),
    message: "Unclosed CSS string literal.".to_owned(),
  });
  source.len()
}

fn is_number_start(bytes: &[u8], idx: usize) -> bool {
  let Some(&b) = bytes.get(idx) else {
    return false;
  };
  if b.is_ascii_digit() {
    return true;
  }
  if b == b'.' {
    return bytes.get(idx + 1).is_some_and(u8::is_ascii_digit);
  }
  if b == b'+' || b == b'-' {
    return match bytes.get(idx + 1) {
      Some(&d) if d.is_ascii_digit() => true,
      Some(b'.') => bytes.get(idx + 2).is_some_and(u8::is_ascii_digit),
      _ => false,
    };
  }
  false
}

fn scan_numeric_token(source: &str, start: usize) -> (CssToken, usize) {
  let bytes = source.as_bytes();
  let mut idx = start;
  if matches!(bytes.get(idx), Some(b'+' | b'-')) {
    idx += 1;
  }
  while bytes.get(idx).is_some_and(u8::is_ascii_digit) {
    idx += 1;
  }
  if bytes.get(idx) == Some(&b'.') && bytes.get(idx + 1).is_some_and(u8::is_ascii_digit) {
    idx += 1;
    while bytes.get(idx).is_some_and(u8::is_ascii_digit) {
      idx += 1;
    }
  }
  if matches!(bytes.get(idx), Some(b'e' | b'E')) {
    let exp_start = idx;
    idx += 1;
    if matches!(bytes.get(idx), Some(b'+' | b'-')) {
      idx += 1;
    }
    let digits_start = idx;
    while bytes.get(idx).is_some_and(u8::is_ascii_digit) {
      idx += 1;
    }
    if idx == digits_start {
      idx = exp_start;
    }
  }
  let number = source[start..idx].to_owned();
  if bytes.get(idx) == Some(&b'%') {
    let end = idx + 1;
    return (
      CssToken { kind: CssTokenKind::Percentage(number), span: ByteSpan::new(start, end) },
      end,
    );
  }
  if is_ident_start(source, idx) {
    let (unit, end) = scan_ident(source, idx);
    return (
      CssToken { kind: CssTokenKind::Dimension { number, unit }, span: ByteSpan::new(start, end) },
      end,
    );
  }
  (CssToken { kind: CssTokenKind::Number(number), span: ByteSpan::new(start, idx) }, idx)
}

fn is_ident_start(source: &str, idx: usize) -> bool {
  let bytes = source.as_bytes();
  let Some(&b) = bytes.get(idx) else {
    return false;
  };
  if b.is_ascii_alphabetic() || b == b'_' || !b.is_ascii() {
    return true;
  }
  if b == b'-' {
    return matches!(
      bytes.get(idx + 1),
      Some(&next) if next.is_ascii_alphabetic() || next == b'_' || next == b'-' || !next.is_ascii()
    );
  }
  false
}

fn is_ident_char_at(source: &str, idx: usize) -> bool {
  source
    .as_bytes()
    .get(idx)
    .is_some_and(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || !b.is_ascii())
}

fn scan_ident(source: &str, start: usize) -> (String, usize) {
  let mut idx = start;
  for (offset, ch) in source[start..].char_indices() {
    if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || !ch.is_ascii() {
      idx = start + offset + ch.len_utf8();
    } else {
      break;
    }
  }
  (source[start..idx].to_owned(), idx)
}

fn scan_punctuation_token(source: &str, start: usize) -> (CssToken, usize) {
  let Some(ch) = source[start..].chars().next() else {
    return (CssToken { kind: CssTokenKind::Delim(' '), span: ByteSpan::new(start, start) }, start);
  };
  let end = start + ch.len_utf8();
  let kind = match ch {
    ':' => CssTokenKind::Colon,
    ';' => CssTokenKind::Semicolon,
    ',' => CssTokenKind::Comma,
    '{' => CssTokenKind::LBrace,
    '}' => CssTokenKind::RBrace,
    '(' => CssTokenKind::LParen,
    ')' => CssTokenKind::RParen,
    '[' => CssTokenKind::LBracket,
    ']' => CssTokenKind::RBracket,
    other => CssTokenKind::Delim(other),
  };
  (CssToken { kind, span: ByteSpan::new(start, end) }, end)
}

#[cfg(test)]
#[path = "lexer_test.rs"]
mod tests;
