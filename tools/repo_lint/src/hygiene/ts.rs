//! TypeScript suppression-comment, `as unknown as T`, and homogeneous-tuple return gates.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  ArrowFunctionExpression,
  Expression,
  Function,
  TSTupleElement,
  TSType,
  TSTypeAnnotation,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::scope::ScopeFlags;

use super::comments::{check_comment_text, is_test_like_path};
use crate::config::{Diagnostic, RepoLintConfig, line_number_at_offset};

const TS_COMMENT_SUPPRESSIONS: &[&str] =
  &["oxlint-disable", "eslint-disable", "@ts-ignore", "@ts-expect-error", "@ts-nocheck"];

pub(super) fn check_ts_hygiene(
  rel: &str,
  content: &str,
  cfg: &RepoLintConfig,
  diags: &mut Vec<Diagnostic>,
) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if let Some(first_err) = parsed.diagnostics.first() {
    let err_line = first_err.labels.as_ref().first().map_or(1, |label| {
      line_number_at_offset(content, usize::try_from(label.offset()).unwrap_or(0))
    });
    diags.push(Diagnostic::error(
      rel,
      err_line,
      "ts-syntax-error",
      format!("TypeScript syntax error: {first_err}"),
    ));
    return;
  }
  let is_test = is_test_like_path(rel);
  let is_allowed_boundary = cfg.topology.allowed_suppression_paths.contains(rel);
  let allow_suppression = is_test || is_allowed_boundary;

  for comment in &parsed.program.comments {
    let start = usize::try_from(comment.span.start).unwrap_or(0);
    let end = usize::try_from(comment.span.end).unwrap_or(0).min(content.len());
    let text = &content[start.min(end)..end];
    let line = line_number_at_offset(content, start);
    check_comment_text(rel, line, text, diags);
    if TS_COMMENT_SUPPRESSIONS.iter().any(|tok| text.contains(tok))
      && !(is_allowed_boundary && comment.is_line() && is_allowed_ts_boundary_suppression(text))
    {
      diags.push(Diagnostic::error(
        rel,
        line,
        "no-suppression",
        "Naked TypeScript lint/compiler suppression comment is forbidden.",
      ));
    }
  }

  let mut visitor = TsHygieneVisitor { rel, source: content, is_test, allow_suppression, diags };
  visitor.visit_program(&parsed.program);
}

#[must_use]
pub(crate) fn is_allowed_ts_boundary_suppression(raw_comment: &str) -> bool {
  let Some(body) = raw_comment.strip_prefix("//") else {
    return false;
  };
  if body.contains('\n') || body.contains('\r') {
    return false;
  }
  let Some(after_directive) = body.trim().strip_prefix("oxlint-disable-next-line") else {
    return false;
  };
  if !after_directive.starts_with([' ', '\t']) {
    return false;
  }
  let Some((rule_part, reason_part)) = after_directive.trim().split_once("--") else {
    return false;
  };
  rule_part.trim() == "typescript/no-unsafe-type-assertion" && !reason_part.trim().is_empty()
}

struct TsHygieneVisitor<'a> {
  rel: &'a str,
  source: &'a str,
  is_test: bool,
  allow_suppression: bool,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for TsHygieneVisitor<'_> {
  fn visit_ts_as_expression(&mut self, it: &oxc_ast::ast::TSAsExpression<'a>) {
    if !self.allow_suppression && is_double_unknown_cast(&it.expression) {
      let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
      self.diags.push(Diagnostic::error(
        self.rel,
        line,
        "no-suppression",
        "Production `as unknown as T` cast is forbidden outside `allowed_suppression_paths` and tests.",
      ));
    }
    walk::walk_ts_as_expression(self, it);
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if !self.is_test {
      check_return_type_tuple(self.rel, self.source, it.return_type.as_deref(), self.diags);
    }
    walk::walk_function(self, it, flags);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    if !self.is_test {
      check_return_type_tuple(self.rel, self.source, it.return_type.as_deref(), self.diags);
    }
    walk::walk_arrow_function_expression(self, it);
  }
}

fn check_return_type_tuple(
  rel: &str,
  source: &str,
  return_type: Option<&TSTypeAnnotation<'_>>,
  diags: &mut Vec<Diagnostic>,
) {
  if let Some(ret) = return_type
    && contains_homogeneous_tuple(&ret.type_annotation, source)
  {
    let line = line_number_at_offset(source, usize::try_from(ret.span.start).unwrap_or(0));
    diags.push(Diagnostic::error(
      rel,
      line,
      "ts-no-homogeneous-tuple",
      "Homogeneous positional tuple return type; return a named `readonly` object instead.",
    ));
  }
}

fn contains_homogeneous_tuple(ty: &TSType<'_>, source: &str) -> bool {
  match ty {
    TSType::TSTupleType(tuple) => {
      if tuple.element_types.len() < 2 {
        return false;
      }
      let mut tags = Vec::with_capacity(tuple.element_types.len());
      for elem in &tuple.element_types {
        if matches!(elem, TSTupleElement::TSNamedTupleMember(_)) {
          return false;
        }
        let span = elem.span();
        let s = usize::try_from(span.start).unwrap_or(0);
        let e = usize::try_from(span.end).unwrap_or(0).min(source.len());
        tags.push(source[s.min(e)..e].trim());
      }
      tags.windows(2).all(|pair| pair[0] == pair[1])
    }
    TSType::TSUnionType(union_ty) => {
      union_ty.types.iter().any(|member| contains_homogeneous_tuple(member, source))
    }
    TSType::TSTypeOperatorType(op) => contains_homogeneous_tuple(&op.type_annotation, source),
    TSType::TSParenthesizedType(paren) => {
      contains_homogeneous_tuple(&paren.type_annotation, source)
    }
    TSType::TSTypeReference(type_ref) => type_ref
      .type_arguments
      .as_ref()
      .is_some_and(|params| params.params.iter().any(|p| contains_homogeneous_tuple(p, source))),
    _ => false,
  }
}

fn is_double_unknown_cast(expr: &Expression<'_>) -> bool {
  match expr {
    Expression::ParenthesizedExpression(paren) => is_double_unknown_cast(&paren.expression),
    Expression::TSAsExpression(inner) => {
      matches!(inner.type_annotation, TSType::TSUnknownKeyword(_))
    }
    _ => false,
  }
}

#[cfg(test)]
#[path = "ts_test.rs"]
mod tests;
