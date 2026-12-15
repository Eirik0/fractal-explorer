//! TypeScript suppression-comment, `as unknown as T`, tuple, bool-param, nested-fn, and native
//! `oxc_ast` rule gates.

mod class_encapsulation;
mod declaration_spacing;
mod dom_and_url;
mod identifier_case;
mod no_side_effect_assert;
mod pure_api_contract;
mod queries;

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  ArrowFunctionExpression,
  Declaration,
  ExportDefaultDeclarationKind,
  Expression,
  FormalParameter,
  FormalParameters,
  Function,
  MethodDefinition,
  MethodDefinitionKind,
  ModuleDeclaration,
  Program,
  PropertyDefinition,
  PropertyKey,
  Statement,
  TSAccessibility,
  TSTupleElement,
  TSType,
  TSTypeAnnotation,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use oxc_syntax::scope::ScopeFlags;

use self::queries::{property_key_name, unwrap_type_expr};
use super::comments::{check_comment_text, is_test_like_path};
use crate::config::{RepoLintConfig, line_number_at_offset};
use crate::diagnostics::Diagnostic;

const TS_COMMENT_SUPPRESSIONS: &[&str] =
  &["oxlint-disable", "eslint-disable", "@ts-ignore", "@ts-expect-error", "@ts-nocheck"];

#[must_use]
pub fn is_allowed_ts_boundary_suppression(raw_comment: &str) -> bool {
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

  if !is_test {
    check_exported_ts_bool_params(rel, content, &parsed.program.body, diags);
  }

  let mut visitor =
    TsHygieneVisitor { rel, source: content, is_test, allow_suppression, fn_body_depth: 0, diags };
  visitor.visit_program(&parsed.program);
  check_ts_ast_rules(rel, content, &parsed.program, is_test, diags);
}

fn check_ts_ast_rules(
  rel: &str,
  source: &str,
  program: &Program<'_>,
  is_test: bool,
  diags: &mut Vec<Diagnostic>,
) {
  let is_config = is_config_ts_path(rel);
  let is_api_contract = rel.ends_with("_api.ts");

  class_encapsulation::check(rel, source, program, diags);
  declaration_spacing::check(rel, source, program, diags);
  identifier_case::check(rel, source, program, is_config, diags);

  if !is_config {
    dom_and_url::check(rel, source, program, diags);
  }
  if !is_test {
    no_side_effect_assert::check(rel, source, program, diags);
  }
  if !is_test && !is_config {
    pure_api_contract::check(rel, source, program, is_api_contract, diags);
  }
}

fn is_config_ts_path(rel: &str) -> bool {
  Path::new(rel)
    .file_name()
    .and_then(|name| name.to_str())
    .is_some_and(|name| name.contains(".config."))
}

struct TsHygieneVisitor<'a> {
  rel: &'a str,
  source: &'a str,
  is_test: bool,
  allow_suppression: bool,
  fn_body_depth: usize,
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

  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    if !self.is_test && is_public_ts_method(it) {
      let name = extract_static_prop_name(&it.key, "method");
      let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
      check_ts_bool_params(self.rel, line, &name, &it.value.params, self.diags);
    }
    walk::walk_method_definition(self, it);
  }

  fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
    if !self.is_test
      && !matches!(it.key, PropertyKey::PrivateIdentifier(_))
      && !matches!(it.accessibility, Some(TSAccessibility::Private | TSAccessibility::Protected))
      && let Some(val) = &it.value
      && let Some(params) = extract_ts_callable_params(val)
    {
      let name = extract_static_prop_name(&it.key, "property");
      let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
      check_ts_bool_params(self.rel, line, &name, params, self.diags);
    }
    walk::walk_property_definition(self, it);
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if !self.is_test {
      check_return_type_tuple(self.rel, self.source, it.return_type.as_deref(), self.diags);
      if self.fn_body_depth > 0
        && it.body.is_some()
        && let Some(id) = &it.id
      {
        let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
        self.diags.push(Diagnostic::error(
          self.rel,
          line,
          "no-nested-named-fns",
          format!(
            "Nested named `function {}` inside a function or method body is forbidden; lift to a module/private helper or use an arrow function.",
            id.name
          ),
        ));
      }
    }
    if it.body.is_some() {
      self.fn_body_depth += 1;
      walk::walk_function(self, it, flags);
      self.fn_body_depth -= 1;
    } else {
      walk::walk_function(self, it, flags);
    }
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    if !self.is_test {
      check_return_type_tuple(self.rel, self.source, it.return_type.as_deref(), self.diags);
    }
    self.fn_body_depth += 1;
    walk::walk_arrow_function_expression(self, it);
    self.fn_body_depth -= 1;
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

fn check_exported_ts_bool_params(
  rel: &str,
  source: &str,
  stmts: &[Statement<'_>],
  diags: &mut Vec<Diagnostic>,
) {
  for stmt in stmts {
    let Some(mod_decl) = stmt.as_module_declaration() else {
      continue;
    };
    match mod_decl {
      ModuleDeclaration::ExportDeclaration(exp) => match &exp.declaration {
        Declaration::FunctionDeclaration(func) => {
          let name = func.id.as_ref().map_or("export", |id| id.name.as_str());
          let line = line_number_at_offset(source, usize::try_from(func.span.start).unwrap_or(0));
          check_ts_bool_params(rel, line, name, &func.params, diags);
        }
        Declaration::VariableDeclaration(var_decl) => {
          let line =
            line_number_at_offset(source, usize::try_from(var_decl.span.start).unwrap_or(0));
          for declarator in &var_decl.declarations {
            if let Some(init) = &declarator.init
              && let Some(params) = extract_ts_callable_params(init)
            {
              let name =
                declarator.id.get_binding_identifier().map_or("export", |id| id.name.as_str());
              check_ts_bool_params(rel, line, name, params, diags);
            }
          }
        }
        _ => {}
      },
      ModuleDeclaration::ExportDefaultDeclaration(def_exp) => {
        let line = line_number_at_offset(source, usize::try_from(def_exp.span.start).unwrap_or(0));
        match &def_exp.declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
            check_ts_bool_params(rel, line, "default", &func.params, diags);
          }
          _ => {
            if let Some(expr) = def_exp.declaration.as_expression()
              && let Some(params) = extract_ts_callable_params(expr)
            {
              check_ts_bool_params(rel, line, "default", params, diags);
            }
          }
        }
      }
      _ => {}
    }
  }
}

fn extract_ts_callable_params<'a, 'b>(
  expr: &'b Expression<'a>,
) -> Option<&'b FormalParameters<'a>> {
  match unwrap_type_expr(expr) {
    Expression::ArrowFunctionExpression(arrow) => Some(&arrow.params),
    Expression::FunctionExpression(func) => Some(&func.params),
    _ => None,
  }
}

const fn is_public_ts_method(method: &MethodDefinition<'_>) -> bool {
  !matches!(method.key, PropertyKey::PrivateIdentifier(_))
    && !matches!(method.accessibility, Some(TSAccessibility::Private | TSAccessibility::Protected))
    && matches!(method.kind, MethodDefinitionKind::Method | MethodDefinitionKind::Constructor)
}

fn check_ts_bool_params(
  rel: &str,
  line: usize,
  name: &str,
  params: &FormalParameters<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  let bool_count = params.items.iter().filter(|param| is_ts_boolean_param(param)).count();
  if bool_count >= 2 {
    diags.push(Diagnostic::error(
      rel,
      line,
      "no-ambiguous-bool-params",
      format!(
        "Public TypeScript signature '{name}' has {bool_count} positional `boolean` parameters; pass a named `readonly` options object instead."
      ),
    ));
  }
}

fn extract_static_prop_name(key: &PropertyKey<'_>, fallback: &str) -> String {
  property_key_name(key).map_or_else(|| fallback.to_owned(), |(name, _)| name)
}

fn is_ts_boolean_param(param: &FormalParameter<'_>) -> bool {
  if let Some(ann) = &param.type_annotation
    && is_ts_boolean_type(&ann.type_annotation)
  {
    return true;
  }
  param.initializer.as_deref().is_some_and(|init| matches!(init, Expression::BooleanLiteral(_)))
}

fn is_ts_boolean_type(ty: &TSType<'_>) -> bool {
  match ty {
    TSType::TSBooleanKeyword(_) => true,
    TSType::TSParenthesizedType(paren) => is_ts_boolean_type(&paren.type_annotation),
    _ => false,
  }
}

#[cfg(test)]
#[path = "ts_test.rs"]
mod tests;
