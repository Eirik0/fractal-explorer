//! Zero-dependency CSS Syntax Level 3 tokenizer preserving UTF-8 byte spans.

use crate::diagnostics::ByteSpan;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum CssTokenKind {
  AtKeyword(String),
  Colon,
  Comma,
  Delimiter(char),
  Dimension { number: String, unit: String },
  Function(String),
  Hash(String),
  Identifier(String),
  LBrace,
  LBracket,
  LParen,
  Number(String),
  Percentage(String),
  RBrace,
  RBracket,
  RParen,
  Semicolon,
  StringLiteral,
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
  let mut index = 0usize;

  while index < bytes.len() {
    let byte = bytes[index];
    if byte.is_ascii_whitespace() {
      let start = index;
      while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
      }
      tokens.push(CssToken { kind: CssTokenKind::Whitespace, span: ByteSpan::new(start, index) });
    } else if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
      index = skip_comment(source, index, errors);
    } else if byte == b'"' || byte == b'\'' {
      let start = index;
      index = scan_string(source, index, byte, errors);
      tokens
        .push(CssToken { kind: CssTokenKind::StringLiteral, span: ByteSpan::new(start, index) });
    } else if byte == b'@' {
      let start = index;
      let next = index + 1;
      if is_identifier_start(source, next) {
        let (name, end) = scan_identifier(source, next);
        index = end;
        tokens
          .push(CssToken { kind: CssTokenKind::AtKeyword(name), span: ByteSpan::new(start, end) });
      } else {
        index += 1;
        tokens
          .push(CssToken { kind: CssTokenKind::Delimiter('@'), span: ByteSpan::new(start, index) });
      }
    } else if byte == b'#' {
      let start = index;
      let next = index + 1;
      if is_identifier_char_at(source, next) {
        let (name, end) = scan_identifier(source, next);
        index = end;
        tokens.push(CssToken { kind: CssTokenKind::Hash(name), span: ByteSpan::new(start, end) });
      } else {
        index += 1;
        tokens
          .push(CssToken { kind: CssTokenKind::Delimiter('#'), span: ByteSpan::new(start, index) });
      }
    } else if is_number_start(bytes, index) {
      let (token, end) = scan_numeric_token(source, index);
      index = end;
      tokens.push(token);
    } else if is_identifier_start(source, index) {
      let start = index;
      let (name, end) = scan_identifier(source, index);
      if bytes.get(end) == Some(&b'(') {
        index = end + 1;
        tokens
          .push(CssToken { kind: CssTokenKind::Function(name), span: ByteSpan::new(start, index) });
      } else {
        index = end;
        tokens
          .push(CssToken { kind: CssTokenKind::Identifier(name), span: ByteSpan::new(start, end) });
      }
    } else {
      let (token, end) = scan_punctuation_token(source, index);
      index = end;
      tokens.push(token);
    }
  }
  tokens
}

fn skip_comment(source: &str, start: usize, errors: &mut Vec<CssSyntaxError>) -> usize {
  let bytes = source.as_bytes();
  let mut index = start + 2;
  while index + 1 < bytes.len() {
    if bytes[index] == b'*' && bytes[index + 1] == b'/' {
      return index + 2;
    }
    index += 1;
  }
  errors.push(CssSyntaxError {
    span: ByteSpan::new(start, source.len()),
    message: "Unclosed `/*` CSS comment.".to_owned(),
  });
  source.len()
}

fn scan_string(source: &str, start: usize, quote: u8, errors: &mut Vec<CssSyntaxError>) -> usize {
  let bytes = source.as_bytes();
  let mut index = start + 1;
  while index < bytes.len() {
    if bytes[index] == b'\\' {
      index += 1;
      if let Some(character) = source[index..].chars().next() {
        index += character.len_utf8();
      }
      continue;
    }
    if bytes[index] == quote {
      return index + 1;
    }
    if bytes[index] == b'\n' {
      errors.push(CssSyntaxError {
        span: ByteSpan::new(start, index),
        message: "Unclosed CSS string literal.".to_owned(),
      });
      return index;
    }
    let character = source[index..].chars().next().unwrap_or(' ');
    index += character.len_utf8();
  }
  errors.push(CssSyntaxError {
    span: ByteSpan::new(start, source.len()),
    message: "Unclosed CSS string literal.".to_owned(),
  });
  source.len()
}

fn is_number_start(bytes: &[u8], index: usize) -> bool {
  let Some(&b) = bytes.get(index) else {
    return false;
  };
  if b.is_ascii_digit() {
    return true;
  }
  if b == b'.' {
    return bytes.get(index + 1).is_some_and(u8::is_ascii_digit);
  }
  if b == b'+' || b == b'-' {
    return match bytes.get(index + 1) {
      Some(&d) if d.is_ascii_digit() => true,
      Some(b'.') => bytes.get(index + 2).is_some_and(u8::is_ascii_digit),
      _ => false,
    };
  }
  false
}

fn scan_numeric_token(source: &str, start: usize) -> (CssToken, usize) {
  let bytes = source.as_bytes();
  let mut index = start;
  if matches!(bytes.get(index), Some(b'+' | b'-')) {
    index += 1;
  }
  while bytes.get(index).is_some_and(u8::is_ascii_digit) {
    index += 1;
  }
  if bytes.get(index) == Some(&b'.') && bytes.get(index + 1).is_some_and(u8::is_ascii_digit) {
    index += 1;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
      index += 1;
    }
  }
  if matches!(bytes.get(index), Some(b'e' | b'E')) {
    let exponent_start = index;
    index += 1;
    if matches!(bytes.get(index), Some(b'+' | b'-')) {
      index += 1;
    }
    let digits_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
      index += 1;
    }
    if index == digits_start {
      index = exponent_start;
    }
  }
  let number = source[start..index].to_owned();
  if bytes.get(index) == Some(&b'%') {
    let end = index + 1;
    return (
      CssToken { kind: CssTokenKind::Percentage(number), span: ByteSpan::new(start, end) },
      end,
    );
  }
  if is_identifier_start(source, index) {
    let (unit, end) = scan_identifier(source, index);
    return (
      CssToken { kind: CssTokenKind::Dimension { number, unit }, span: ByteSpan::new(start, end) },
      end,
    );
  }
  (CssToken { kind: CssTokenKind::Number(number), span: ByteSpan::new(start, index) }, index)
}

fn is_identifier_start(source: &str, index: usize) -> bool {
  let bytes = source.as_bytes();
  let Some(&b) = bytes.get(index) else {
    return false;
  };
  if b.is_ascii_alphabetic() || b == b'_' || !b.is_ascii() {
    return true;
  }
  if b == b'-' {
    return matches!(
      bytes.get(index + 1),
      Some(&next) if next.is_ascii_alphabetic() || next == b'_' || next == b'-' || !next.is_ascii()
    );
  }
  false
}

fn is_identifier_char_at(source: &str, index: usize) -> bool {
  source
    .as_bytes()
    .get(index)
    .is_some_and(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || !b.is_ascii())
}

fn scan_identifier(source: &str, start: usize) -> (String, usize) {
  let mut index = start;
  for (offset, character) in source[start..].char_indices() {
    if character.is_ascii_alphanumeric()
      || character == '-'
      || character == '_'
      || !character.is_ascii()
    {
      index = start + offset + character.len_utf8();
    } else {
      break;
    }
  }
  (source[start..index].to_owned(), index)
}

fn scan_punctuation_token(source: &str, start: usize) -> (CssToken, usize) {
  let Some(character) = source[start..].chars().next() else {
    return (
      CssToken { kind: CssTokenKind::Delimiter(' '), span: ByteSpan::new(start, start) },
      start,
    );
  };
  let end = start + character.len_utf8();
  let kind = match character {
    ':' => CssTokenKind::Colon,
    ';' => CssTokenKind::Semicolon,
    ',' => CssTokenKind::Comma,
    '{' => CssTokenKind::LBrace,
    '}' => CssTokenKind::RBrace,
    '(' => CssTokenKind::LParen,
    ')' => CssTokenKind::RParen,
    '[' => CssTokenKind::LBracket,
    ']' => CssTokenKind::RBracket,
    other => CssTokenKind::Delimiter(other),
  };
  (CssToken { kind, span: ByteSpan::new(start, end) }, end)
}

#[cfg(test)]
#[path = "lexer_test.rs"]
mod tests;
