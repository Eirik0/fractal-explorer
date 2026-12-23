//! Recursive-descent CSS stylesheet parser with shared delimiter-depth tracking and nesting
//! support.

use super::lexer::{CssSyntaxError, CssToken, CssTokenKind, tokenize_css};
use crate::diagnostics::ByteSpan;

#[derive(Clone, Debug)]
pub(super) struct CssDeclaration {
  pub(super) name: String,
  pub(super) name_span: ByteSpan,
  pub(super) declaration_span: ByteSpan,
  pub(super) has_semicolon: bool,
  pub(super) value_tokens: Vec<CssToken>,
  pub(super) important_span: Option<ByteSpan>,
}

#[derive(Clone, Debug)]
pub(super) struct CssRule {
  pub(super) selector: String,
  pub(super) selector_span: ByteSpan,
  pub(super) span: ByteSpan,
  pub(super) block_open_end: usize,
  pub(super) declarations: Vec<CssDeclaration>,
  pub(super) nested: Vec<CssNode>,
}

#[derive(Clone, Debug)]
pub(super) struct CssAtRule {
  pub(super) name: String,
  pub(super) prelude: Vec<CssToken>,
  pub(super) span: ByteSpan,
  pub(super) block_open_end: Option<usize>,
  pub(super) declarations: Vec<CssDeclaration>,
  pub(super) items: Vec<CssNode>,
}

#[derive(Clone, Debug)]
pub(super) enum CssNode {
  AtRule(CssAtRule),
  Rule(CssRule),
}

impl CssNode {
  #[must_use]
  pub(super) const fn span(&self) -> ByteSpan {
    match self {
      Self::AtRule(at_rule) => at_rule.span,
      Self::Rule(rule) => rule.span,
    }
  }
}

#[derive(Clone, Debug)]
pub(super) struct CssStylesheet {
  pub(super) items: Vec<CssNode>,
  pub(super) errors: Vec<CssSyntaxError>,
}

#[derive(Default)]
struct DelimiterDepth {
  parens: usize,
  brackets: usize,
}

impl DelimiterDepth {
  const fn is_top_level(&self) -> bool {
    self.parens == 0 && self.brackets == 0
  }

  fn track(&mut self, token: &CssToken, context: &str, errors: &mut Vec<CssSyntaxError>) {
    match token.kind {
      CssTokenKind::LParen | CssTokenKind::Function(_) => self.parens += 1,
      CssTokenKind::RParen => {
        if self.parens == 0 {
          errors.push(CssSyntaxError {
            span: token.span,
            message: format!("Unexpected closing `)` in {context}."),
          });
        } else {
          self.parens -= 1;
        }
      }
      CssTokenKind::LBracket => self.brackets += 1,
      CssTokenKind::RBracket => {
        if self.brackets == 0 {
          errors.push(CssSyntaxError {
            span: token.span,
            message: format!("Unexpected closing `]` in {context}."),
          });
        } else {
          self.brackets -= 1;
        }
      }
      _ => {}
    }
  }
}

/// Tokenize and parse a CSS stylesheet into a structured node tree with syntax diagnostics.
#[must_use]
pub(super) fn parse_stylesheet(source: &str) -> CssStylesheet {
  let mut errors = Vec::new();
  let tokens = tokenize_css(source, &mut errors);
  let mut cursor = 0usize;
  let items = parse_node_list(source, &tokens, &mut cursor, false, &mut errors);
  CssStylesheet { items, errors }
}

fn parse_node_list(
  source: &str,
  tokens: &[CssToken],
  cursor: &mut usize,
  stop_at_rbrace: bool,
  errors: &mut Vec<CssSyntaxError>,
) -> Vec<CssNode> {
  let mut items = Vec::new();
  while *cursor < tokens.len() {
    skip_whitespace_and_semicolons(tokens, cursor);
    let Some(token) = tokens.get(*cursor) else {
      break;
    };
    match &token.kind {
      CssTokenKind::RBrace => {
        if stop_at_rbrace {
          *cursor += 1;
          return items;
        }
        errors.push(CssSyntaxError {
          span: token.span,
          message: "Unexpected closing `}` in stylesheet.".to_owned(),
        });
        *cursor += 1;
      }
      CssTokenKind::AtKeyword(_) => {
        if let Some(at_rule) = parse_at_rule(source, tokens, cursor, false, errors) {
          items.push(CssNode::AtRule(at_rule));
        }
      }
      _ => {
        if let Some(rule) = parse_qualified_rule(source, tokens, cursor, errors) {
          items.push(CssNode::Rule(rule));
        }
      }
    }
  }
  if stop_at_rbrace {
    let end = source.len();
    errors.push(CssSyntaxError {
      span: ByteSpan::new(end, end),
      message: "Unclosed `{` block in stylesheet.".to_owned(),
    });
  }
  items
}

fn parse_at_rule(
  source: &str,
  tokens: &[CssToken],
  cursor: &mut usize,
  in_style_rule: bool,
  errors: &mut Vec<CssSyntaxError>,
) -> Option<CssAtRule> {
  let first = tokens.get(*cursor)?;
  let at_start = first.span.start();
  let CssTokenKind::AtKeyword(raw_name) = &first.kind else {
    return None;
  };
  let name = raw_name.to_ascii_lowercase();
  *cursor += 1;

  let mut prelude = Vec::new();
  let mut depth = DelimiterDepth::default();
  while let Some(token) = tokens.get(*cursor) {
    if depth.is_top_level() {
      match token.kind {
        CssTokenKind::Semicolon => {
          let semicolon_end = token.span.end();
          *cursor += 1;
          return Some(CssAtRule {
            name,
            prelude,
            span: ByteSpan::new(at_start, semicolon_end),
            block_open_end: None,
            declarations: Vec::new(),
            items: Vec::new(),
          });
        }
        CssTokenKind::LBrace => {
          let brace_end = token.span.end();
          *cursor += 1;
          return Some(parse_at_rule_body(
            source,
            tokens,
            cursor,
            (name, prelude, at_start, brace_end, in_style_rule),
            errors,
          ));
        }
        CssTokenKind::RBrace => {
          let end = prelude.last().map_or_else(|| first.span.end(), |t| t.span.end());
          return Some(CssAtRule {
            name,
            prelude,
            span: ByteSpan::new(at_start, end),
            block_open_end: None,
            declarations: Vec::new(),
            items: Vec::new(),
          });
        }
        _ => {}
      }
    }
    depth.track(token, "at-rule prelude", errors);
    prelude.push(token.clone());
    *cursor += 1;
  }
  if !depth.is_top_level() {
    let end = source.len();
    errors.push(CssSyntaxError {
      span: ByteSpan::new(end, end),
      message: format!("Unclosed delimiter in `@{name}` prelude."),
    });
  }
  Some(CssAtRule {
    name,
    prelude,
    span: ByteSpan::new(at_start, source.len()),
    block_open_end: None,
    declarations: Vec::new(),
    items: Vec::new(),
  })
}

fn parse_at_rule_body(
  source: &str,
  tokens: &[CssToken],
  cursor: &mut usize,
  header: (String, Vec<CssToken>, usize, usize, bool),
  errors: &mut Vec<CssSyntaxError>,
) -> CssAtRule {
  let (name, prelude, at_start, brace_end, in_style_rule) = header;
  let is_declaration_only = matches!(
    name.as_str(),
    "font-face" | "property" | "page" | "counter-style" | "font-palette-values"
  );
  if is_declaration_only || in_style_rule {
    let (declarations, items, close_end) = parse_block_contents(source, tokens, cursor, errors);
    CssAtRule {
      name,
      prelude,
      span: ByteSpan::new(at_start, close_end.max(brace_end)),
      block_open_end: Some(brace_end),
      declarations,
      items,
    }
  } else {
    let items = parse_node_list(source, tokens, cursor, true, errors);
    let close_end = tokens.get(cursor.saturating_sub(1)).map_or(source.len(), |t| t.span.end());
    CssAtRule {
      name,
      prelude,
      span: ByteSpan::new(at_start, close_end.max(brace_end)),
      block_open_end: Some(brace_end),
      declarations: Vec::new(),
      items,
    }
  }
}

fn parse_qualified_rule(
  source: &str,
  tokens: &[CssToken],
  cursor: &mut usize,
  errors: &mut Vec<CssSyntaxError>,
) -> Option<CssRule> {
  let start_index = *cursor;
  let mut depth = DelimiterDepth::default();
  let mut selector_end_index = start_index;

  while let Some(token) = tokens.get(*cursor) {
    if depth.is_top_level() {
      if token.kind == CssTokenKind::LBrace {
        let brace_end = token.span.end();
        let (selector, selector_span) =
          extract_trimmed_span(source, &tokens[start_index..selector_end_index], token.span);
        *cursor += 1;
        let (declarations, nested, close_end) =
          parse_block_contents(source, tokens, cursor, errors);
        return Some(CssRule {
          selector,
          selector_span,
          span: ByteSpan::new(selector_span.start(), close_end.max(brace_end)),
          block_open_end: brace_end,
          declarations,
          nested,
        });
      }
      if token.kind == CssTokenKind::RBrace {
        let (_, bad_span) =
          extract_trimmed_span(source, &tokens[start_index..selector_end_index], token.span);
        errors.push(CssSyntaxError {
          span: bad_span,
          message: "Unexpected `}` before rule `{` block.".to_owned(),
        });
        return None;
      }
    }
    depth.track(token, "CSS selector", errors);
    *cursor += 1;
    selector_end_index = *cursor;
  }

  let (_, end_span) = extract_trimmed_span(
    source,
    &tokens[start_index..selector_end_index],
    ByteSpan::new(source.len(), source.len()),
  );
  errors.push(CssSyntaxError {
    span: end_span,
    message: "Expected `{` to open CSS rule block.".to_owned(),
  });
  None
}

fn parse_block_contents(
  source: &str,
  tokens: &[CssToken],
  cursor: &mut usize,
  errors: &mut Vec<CssSyntaxError>,
) -> (Vec<CssDeclaration>, Vec<CssNode>, usize) {
  let mut declarations = Vec::new();
  let mut nested = Vec::new();

  while *cursor < tokens.len() {
    skip_whitespace_and_semicolons(tokens, cursor);
    let Some(token) = tokens.get(*cursor) else {
      break;
    };
    if token.kind == CssTokenKind::RBrace {
      let close_end = token.span.end();
      *cursor += 1;
      return (declarations, nested, close_end);
    }
    if matches!(token.kind, CssTokenKind::AtKeyword(_)) {
      if let Some(at_rule) = parse_at_rule(source, tokens, cursor, true, errors) {
        nested.push(CssNode::AtRule(at_rule));
      }
      continue;
    }
    if looks_like_nested_rule(tokens, *cursor) {
      if let Some(rule) = parse_qualified_rule(source, tokens, cursor, errors) {
        nested.push(CssNode::Rule(rule));
      }
      continue;
    }
    if let Some(declaration) = parse_declaration(source, tokens, cursor, errors) {
      declarations.push(declaration);
    }
  }

  let end = source.len();
  errors.push(CssSyntaxError {
    span: ByteSpan::new(end, end),
    message: "Unclosed `{` declaration block.".to_owned(),
  });
  (declarations, nested, end)
}

fn looks_like_nested_rule(tokens: &[CssToken], start: usize) -> bool {
  let mut index = start;
  let mut paren_depth = 0usize;
  let mut bracket_depth = 0usize;

  while let Some(token) = tokens.get(index) {
    match token.kind {
      CssTokenKind::LParen | CssTokenKind::Function(_) => paren_depth += 1,
      CssTokenKind::RParen => paren_depth = paren_depth.saturating_sub(1),
      CssTokenKind::LBracket => bracket_depth += 1,
      CssTokenKind::RBracket => bracket_depth = bracket_depth.saturating_sub(1),
      CssTokenKind::Semicolon | CssTokenKind::RBrace if paren_depth == 0 && bracket_depth == 0 => {
        return false;
      }
      CssTokenKind::LBrace if paren_depth == 0 && bracket_depth == 0 => return true,
      _ => {}
    }
    index += 1;
  }
  false
}

fn parse_declaration(
  source: &str,
  tokens: &[CssToken],
  cursor: &mut usize,
  errors: &mut Vec<CssSyntaxError>,
) -> Option<CssDeclaration> {
  let first = tokens.get(*cursor)?;
  let CssTokenKind::Identifier(name) = &first.kind else {
    errors.push(CssSyntaxError {
      span: first.span,
      message: "Expected CSS property name in declaration block.".to_owned(),
    });
    advance_to_declaration_end(tokens, cursor);
    return None;
  };
  let name = name.clone();
  let name_span = first.span;
  *cursor += 1;

  skip_whitespace(tokens, cursor);
  if !matches!(tokens.get(*cursor).map(|t| &t.kind), Some(CssTokenKind::Colon)) {
    let error_span = tokens.get(*cursor).map_or(name_span, |t| t.span);
    errors.push(CssSyntaxError {
      span: error_span,
      message: format!("Expected `:` after CSS property `{name}`."),
    });
    advance_to_declaration_end(tokens, cursor);
    return None;
  }
  let colon_end = tokens.get(*cursor).map_or_else(|| name_span.end(), |t| t.span.end());
  *cursor += 1;

  let mut value_tokens = Vec::new();
  let mut depth = DelimiterDepth::default();
  let mut has_semicolon = false;
  let mut semicolon_end: Option<usize> = None;
  let value_context = format!("value of `{name}`");
  while let Some(token) = tokens.get(*cursor) {
    if depth.is_top_level() {
      if token.kind == CssTokenKind::Semicolon {
        has_semicolon = true;
        semicolon_end = Some(token.span.end());
        *cursor += 1;
        break;
      }
      if token.kind == CssTokenKind::RBrace {
        break;
      }
    }
    depth.track(token, &value_context, errors);
    value_tokens.push(token.clone());
    *cursor += 1;
  }

  if !depth.is_top_level() {
    let end = value_tokens.last().map_or(source.len(), |t| t.span.end());
    errors.push(CssSyntaxError {
      span: ByteSpan::new(name_span.start(), end),
      message: format!("Unclosed delimiter in value of `{name}`."),
    });
  }

  let last_non_whitespace_end = value_tokens
    .iter()
    .rev()
    .find(|t| t.kind != CssTokenKind::Whitespace)
    .map_or(colon_end, |t| t.span.end());
  let declaration_end = semicolon_end.unwrap_or(last_non_whitespace_end);
  let declaration_span = ByteSpan::new(name_span.start(), declaration_end.max(name_span.start()));
  let important_span = extract_important_span(&mut value_tokens);
  Some(CssDeclaration {
    name,
    name_span,
    declaration_span,
    has_semicolon,
    value_tokens,
    important_span,
  })
}

fn extract_important_span(value_tokens: &mut Vec<CssToken>) -> Option<ByteSpan> {
  while matches!(value_tokens.last().map(|t| &t.kind), Some(CssTokenKind::Whitespace)) {
    value_tokens.pop();
  }
  let last_index = value_tokens.len().checked_sub(1)?;
  let is_important_identifier = matches!(
    &value_tokens[last_index].kind,
    CssTokenKind::Identifier(identifier) if identifier.eq_ignore_ascii_case("important")
  );
  if !is_important_identifier {
    return None;
  }
  let mut bang_index = last_index;
  while bang_index > 0 {
    bang_index -= 1;
    match value_tokens[bang_index].kind {
      CssTokenKind::Whitespace => {}
      CssTokenKind::Delimiter('!') => {
        let span =
          ByteSpan::new(value_tokens[bang_index].span.start(), value_tokens[last_index].span.end());
        value_tokens.truncate(bang_index);
        return Some(span);
      }
      _ => return None,
    }
  }
  None
}

fn advance_to_declaration_end(tokens: &[CssToken], cursor: &mut usize) {
  while let Some(token) = tokens.get(*cursor) {
    match token.kind {
      CssTokenKind::Semicolon => {
        *cursor += 1;
        return;
      }
      CssTokenKind::RBrace => return,
      _ => *cursor += 1,
    }
  }
}

fn extract_trimmed_span(
  source: &str,
  slice: &[CssToken],
  fallback: ByteSpan,
) -> (String, ByteSpan) {
  let first = slice.iter().find(|t| t.kind != CssTokenKind::Whitespace);
  let last = slice.iter().rev().find(|t| t.kind != CssTokenKind::Whitespace);
  let (Some(first), Some(last)) = (first, last) else {
    return (String::new(), fallback);
  };
  let start = first.span.start();
  let end = last.span.end();
  (source[start..end].to_owned(), ByteSpan::new(start, end))
}

fn skip_whitespace(tokens: &[CssToken], cursor: &mut usize) {
  while matches!(tokens.get(*cursor).map(|t| &t.kind), Some(CssTokenKind::Whitespace)) {
    *cursor += 1;
  }
}

fn skip_whitespace_and_semicolons(tokens: &[CssToken], cursor: &mut usize) {
  while matches!(
    tokens.get(*cursor).map(|t| &t.kind),
    Some(CssTokenKind::Whitespace | CssTokenKind::Semicolon)
  ) {
    *cursor += 1;
  }
}

#[cfg(test)]
#[path = "parser_test.rs"]
mod tests;
