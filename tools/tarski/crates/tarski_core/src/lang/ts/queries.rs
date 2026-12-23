//! Shared `oxc_ast` predicates, identifier-casing checks, and span helpers for TypeScript rules.

use oxc_ast::ast::{
  BindingPattern,
  ChainElement,
  Expression,
  MemberExpression,
  PropertyKey,
  UnaryOperator,
};
use oxc_span::{GetSpan, Span};

use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};

/// Build a TypeScript rule diagnostic with a `ByteSpan` derived from `span`.
#[must_use]
pub(super) fn ts_diagnostic(
  path: &RepoPath,
  source: &str,
  span: Span,
  rule: &str,
  message: String,
) -> Diagnostic {
  let byte_span = span_to_byte_span(span, source.len());
  let line = line_number_at_offset(source, byte_span.start());
  Diagnostic::error(path, line, rule, message).with_span(byte_span)
}

/// Convert an `oxc_span::Span` into a clamped half-open `ByteSpan`.
#[must_use]
pub(super) fn span_to_byte_span(span: Span, source_len: usize) -> ByteSpan {
  let start = usize::try_from(span.start).unwrap_or(0).min(source_len);
  let end = usize::try_from(span.end).unwrap_or(start).min(source_len).max(start);
  ByteSpan::new(start, end)
}

/// Return `true` if `name` is strict camelCase (word-cased acronyms, allowing `2D`/`3D`/`4D`).
#[must_use]
pub(super) fn is_strict_camel_case(name: &str) -> bool {
  let normalized = normalize_dimension_tokens(name);
  let bytes = normalized.as_bytes();
  let Some(&first) = bytes.first() else {
    return false;
  };
  first.is_ascii_lowercase()
    && bytes.iter().all(u8::is_ascii_alphanumeric)
    && !has_consecutive_uppercase(bytes)
}

/// Return `true` if `name` is valid for a TypeScript generic type parameter (`T` or `TValue`).
#[must_use]
pub(super) fn is_type_parameter_pascal_case(name: &str) -> bool {
  let bytes = name.as_bytes();
  if bytes.len() == 1 && bytes[0].is_ascii_uppercase() {
    return true;
  }
  let remainder = if bytes.len() >= 2 && bytes[0] == b'T' && bytes[1].is_ascii_uppercase() {
    &name[1..]
  } else {
    name
  };
  is_strict_pascal_case(remainder)
}

/// Return `true` if `name` is strict `PascalCase` (allowing axis prefixes `XAxis`/`YAxis`/`ZAxis`
/// and dimension tokens `Canvas2D`).
#[must_use]
pub(super) fn is_strict_pascal_case(name: &str) -> bool {
  let normalized = normalize_dimension_tokens(name);
  let bytes = normalized.as_bytes();
  let candidate = if bytes.len() >= 3
    && matches!(bytes[0], b'X' | b'Y' | b'Z')
    && bytes[1].is_ascii_uppercase()
    && (bytes[2].is_ascii_lowercase() || bytes[2].is_ascii_digit())
  {
    &normalized[1..]
  } else {
    normalized.as_str()
  };
  let candidate_bytes = candidate.as_bytes();
  let Some(&first) = candidate_bytes.first() else {
    return false;
  };
  first.is_ascii_uppercase()
    && candidate_bytes.iter().all(u8::is_ascii_alphanumeric)
    && !has_consecutive_uppercase(candidate_bytes)
}

/// Strip `ParenthesizedExpression`, `TSAsExpression`, and `TSSatisfiesExpression` wrappers.
#[must_use]
pub(super) fn unwrap_type_expression<'a, 'b>(
  mut expression: &'b Expression<'a>,
) -> &'b Expression<'a> {
  loop {
    match expression {
      Expression::ParenthesizedExpression(paren) => expression = &paren.expression,
      Expression::TSAsExpression(ts_as) => expression = &ts_as.expression,
      Expression::TSSatisfiesExpression(ts_sat) => expression = &ts_sat.expression,
      _ => return expression,
    }
  }
}

/// Extract a static member name and key span from a `PropertyKey`.
#[must_use]
pub(super) fn property_key_name(key: &PropertyKey<'_>) -> Option<(String, Span)> {
  match key {
    PropertyKey::StaticIdentifier(identifier) => {
      Some((identifier.name.to_string(), identifier.span))
    }
    PropertyKey::PrivateIdentifier(identifier) => {
      Some((identifier.name.to_string(), identifier.span))
    }
    PropertyKey::StaticStringLiteral(literal) => {
      let text = literal.value.as_str()?;
      is_unquoted_identifier(text).then(|| (text.to_owned(), literal.span))
    }
    PropertyKey::StaticNumericLiteral(_) | PropertyKey::StaticBigIntLiteral(_) => None,
    _ => {
      let expression = key.as_expression()?;
      let text = static_string_expression(expression)?;
      is_unquoted_identifier(text).then(|| (text.to_owned(), key.span()))
    }
  }
}

/// Extract a static property name from a `MemberExpression` (static or computed string literal).
#[must_use]
pub(super) fn member_property_name<'a>(member: &'a MemberExpression<'a>) -> Option<&'a str> {
  match member {
    MemberExpression::StaticMemberExpression(static_m) => Some(static_m.property.name.as_str()),
    MemberExpression::ComputedMemberExpression(comp) => static_string_expression(&comp.expression),
    MemberExpression::PrivateFieldExpression(_) => None,
  }
}

/// Extract static string content from a `StringLiteral` or 0-expression `TemplateLiteral`.
#[must_use]
pub(super) fn static_string_expression<'a>(expression: &'a Expression<'a>) -> Option<&'a str> {
  match expression {
    Expression::StringLiteral(literal) => literal.value.as_str(),
    Expression::TemplateLiteral(tpl) if tpl.expressions.is_empty() => {
      tpl.quasis.first().and_then(|q| q.value.cooked.as_ref().and_then(|s| s.as_str()))
    }
    _ => None,
  }
}

/// Unwrap an expression that may be wrapped in a `ChainExpression` to get its inner
/// `MemberExpression`.
#[must_use]
pub(super) fn as_member_expression<'a, 'b>(
  expression: &'b Expression<'a>,
) -> Option<&'b MemberExpression<'a>> {
  match expression {
    Expression::ChainExpression(chain) => chain.expression.as_member_expression(),
    _ => expression.as_member_expression(),
  }
}

/// Unwrap an expression that may be wrapped in a `ChainExpression` to get its inner
/// `CallExpression`.
#[must_use]
pub(super) fn as_call_expression<'a, 'b>(
  expression: &'b Expression<'a>,
) -> Option<&'b oxc_ast::ast::CallExpression<'a>> {
  match expression {
    Expression::CallExpression(call) => Some(call),
    Expression::ChainExpression(chain) => match &chain.expression {
      ChainElement::CallExpression(call) => Some(call),
      _ => None,
    },
    _ => None,
  }
}

/// Unwrap parenthesized identifier expressions to their identifier name.
#[must_use]
pub(super) fn unwrap_chain_identifier<'a>(expression: &'a Expression<'a>) -> Option<&'a str> {
  match expression {
    Expression::Identifier(identifier) => Some(identifier.name.as_str()),
    Expression::ParenthesizedExpression(paren) => unwrap_chain_identifier(&paren.expression),
    _ => None,
  }
}

/// Collect all binding identifier `(name, span)` leaves from a `BindingPattern`.
pub(super) fn collect_binding_identifiers<'a>(
  pattern: &BindingPattern<'a>,
  out: &mut Vec<(&'a str, Span)>,
) {
  match pattern {
    BindingPattern::BindingIdentifier(identifier) => {
      out.push((identifier.name.as_str(), identifier.span));
    }
    BindingPattern::AssignmentPattern(assign) => collect_binding_identifiers(&assign.left, out),
    BindingPattern::ArrayPattern(array) => {
      for element in array.elements.iter().flatten() {
        collect_binding_identifiers(element, out);
      }
      if let Some(rest) = &array.rest {
        collect_binding_identifiers(&rest.argument, out);
      }
    }
    BindingPattern::ObjectPattern(object_pattern) => {
      for property in &object_pattern.properties {
        collect_binding_identifiers(&property.value, out);
      }
      if let Some(rest) = &object_pattern.rest {
        collect_binding_identifiers(&rest.argument, out);
      }
    }
  }
}

/// Return `true` when `expression` is a compile-time primitive literal expression (including
/// `Math.PI`, unary/binary compositions, template literals without expressions, and `as const`).
#[must_use]
pub(super) fn is_primitive_literal_initializer(expression: &Expression<'_>) -> bool {
  match expression {
    Expression::BooleanLiteral(_)
    | Expression::NumericLiteral(_)
    | Expression::StringLiteral(_)
    | Expression::BigIntLiteral(_) => true,
    Expression::TemplateLiteral(tpl) => tpl.expressions.is_empty(),
    Expression::StaticMemberExpression(member) => {
      matches!(&member.object, Expression::Identifier(object_identifier) if object_identifier.name == "Math")
        && is_upper_case(member.property.name.as_str())
    }
    Expression::UnaryExpression(unary) => {
      matches!(
        unary.operator,
        UnaryOperator::UnaryNegation
          | UnaryOperator::UnaryPlus
          | UnaryOperator::LogicalNot
          | UnaryOperator::BitwiseNot
      ) && is_primitive_literal_initializer(&unary.argument)
    }
    Expression::BinaryExpression(bin) => {
      is_primitive_literal_initializer(&bin.left) && is_primitive_literal_initializer(&bin.right)
    }
    Expression::TSAsExpression(ts_as) => is_primitive_literal_initializer(&ts_as.expression),
    Expression::ParenthesizedExpression(paren) => {
      is_primitive_literal_initializer(&paren.expression)
    }
    _ => false,
  }
}

/// Return `true` if `name` is `UPPER_CASE` (`A-Z`, `0-9`, single `_` separators).
#[must_use]
pub(super) fn is_upper_case(name: &str) -> bool {
  let bytes = name.as_bytes();
  let Some(&first) = bytes.first() else {
    return false;
  };
  if !first.is_ascii_uppercase() {
    return false;
  }
  let mut previous_underscore = false;
  for &b in &bytes[1..] {
    if b == b'_' {
      if previous_underscore {
        return false;
      }
      previous_underscore = true;
    } else if b.is_ascii_uppercase() || b.is_ascii_digit() {
      previous_underscore = false;
    } else {
      return false;
    }
  }
  !previous_underscore
}

fn is_unquoted_identifier(raw: &str) -> bool {
  let bytes = raw.as_bytes();
  let Some(&first) = bytes.first() else {
    return false;
  };
  let valid_start = first.is_ascii_alphabetic() || first == b'_' || first == b'$';
  valid_start && bytes[1..].iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

fn normalize_dimension_tokens(name: &str) -> String {
  let bytes = name.as_bytes();
  let mut out = String::with_capacity(name.len());
  let mut index = 0usize;
  while index < bytes.len() {
    let previous_lower = index > 0 && bytes[index - 1].is_ascii_lowercase();
    let is_dimension_digit = matches!(bytes[index], b'2' | b'3' | b'4');
    let next_is_d = bytes.get(index + 1) == Some(&b'D');
    let valid_after = match (bytes.get(index + 2), bytes.get(index + 3)) {
      (None, _) => true,
      (Some(&a), Some(&b)) if a.is_ascii_uppercase() && b.is_ascii_lowercase() => true,
      _ => false,
    };
    if previous_lower && is_dimension_digit && next_is_d && valid_after {
      out.push(char::from(bytes[index]));
      out.push('d');
      index += 2;
      continue;
    }
    let character = name[index..].chars().next().unwrap_or(' ');
    out.push(character);
    index += character.len_utf8();
  }
  out
}

fn has_consecutive_uppercase(bytes: &[u8]) -> bool {
  bytes.windows(2).any(|pair| pair[0].is_ascii_uppercase() && pair[1].is_ascii_uppercase())
}

#[cfg(test)]
#[path = "queries_test.rs"]
mod tests;
