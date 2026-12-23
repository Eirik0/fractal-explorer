//! TypeScript suppression-comment, `as unknown as T`, homogeneous-tuple, bool-param, and
//! nested-fn hygiene gates.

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
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::queries::{property_key_name, unwrap_type_expression};
use crate::config::{TarskiConfig, line_number_at_offset};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::comments::check_comment_text;
use crate::rules::{RULE_NO_AMBIGUOUS_BOOL_PARAMS, RULE_NO_NESTED_NAMED_FNS, RULE_NO_SUPPRESSION};

const TS_COMMENT_SUPPRESSIONS: &[&str] =
  &["oxlint-disable", "eslint-disable", "@ts-ignore", "@ts-expect-error", "@ts-nocheck"];

#[derive(Clone, Copy)]
pub(super) struct TsHygieneScope {
  pub(super) is_test: bool,
  pub(super) is_test_suite: bool,
}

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

pub(super) fn ts_program_uses_allowed_suppression(
  path: &str,
  source: &str,
  program: &Program<'_>,
) -> bool {
  for comment in &program.comments {
    let start = usize::try_from(comment.span.start).unwrap_or(0);
    let end = usize::try_from(comment.span.end).unwrap_or(0).min(source.len());
    let text = &source[start.min(end)..end];
    if comment.is_line()
      && TS_COMMENT_SUPPRESSIONS.iter().any(|token| text.contains(token))
      && is_allowed_ts_boundary_suppression(text)
    {
      return true;
    }
  }
  if crate::rules::comments::is_test_like_path(path) {
    return false;
  }
  let mut finder = DoubleUnknownFinder { found: false };
  finder.visit_program(program);
  finder.found
}

pub(super) fn check_ts_ast_hygiene(
  file: (&RepoPath, &str),
  program: &Program<'_>,
  config: &TarskiConfig,
  scope: TsHygieneScope,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (path, content) = file;
  let is_allowed_boundary = config.topology.allowed_suppression_paths.contains(path.as_str());
  let allow_suppression = scope.is_test || is_allowed_boundary;

  for comment in &program.comments {
    let start = usize::try_from(comment.span.start).unwrap_or(0);
    let end = usize::try_from(comment.span.end).unwrap_or(0).min(content.len());
    let text = &content[start.min(end)..end];
    let line = line_number_at_offset(content, start);
    check_comment_text(path, line, text, diagnostics);
    if TS_COMMENT_SUPPRESSIONS.iter().any(|token| text.contains(token))
      && !(is_allowed_boundary && comment.is_line() && is_allowed_ts_boundary_suppression(text))
    {
      diagnostics.push(Diagnostic::error(
        path,
        line,
        RULE_NO_SUPPRESSION,
        "Naked TypeScript lint/compiler suppression comment is forbidden.",
      ));
    }
  }

  if !scope.is_test_suite {
    check_exported_ts_bool_params(path, content, &program.body, diagnostics);
  }

  let mut visitor = TsHygieneVisitor {
    path,
    source: content,
    is_test: scope.is_test_suite,
    allow_suppression,
    fn_body_depth: 0,
    diagnostics,
  };
  visitor.visit_program(program);
}

struct DoubleUnknownFinder {
  found: bool,
}

impl<'a> Visit<'a> for DoubleUnknownFinder {
  fn visit_ts_as_expression(&mut self, it: &oxc_ast::ast::TSAsExpression<'a>) {
    if self.found {
      return;
    }
    if is_double_unknown_cast(&it.expression) {
      self.found = true;
      return;
    }
    walk::walk_ts_as_expression(self, it);
  }
}

struct TsHygieneVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  is_test: bool,
  allow_suppression: bool,
  fn_body_depth: usize,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for TsHygieneVisitor<'_> {
  fn visit_ts_as_expression(&mut self, it: &oxc_ast::ast::TSAsExpression<'a>) {
    if !self.allow_suppression && is_double_unknown_cast(&it.expression) {
      let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
      self.diagnostics.push(Diagnostic::error(
        self.path,
        line,
        RULE_NO_SUPPRESSION,
        "Production `as unknown as T` cast is forbidden outside `allowed_suppression_paths` and tests.",
      ));
    }
    walk::walk_ts_as_expression(self, it);
  }

  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    if !self.is_test && is_public_ts_method(it) {
      let name = extract_static_property_name(&it.key, "method");
      let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
      check_ts_bool_params(self.path, line, &name, &it.value.params, self.diagnostics);
    }
    walk::walk_method_definition(self, it);
  }

  fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
    if !self.is_test
      && !matches!(it.key, PropertyKey::PrivateIdentifier(_))
      && !matches!(it.accessibility, Some(TSAccessibility::Private | TSAccessibility::Protected))
      && let Some(value) = &it.value
      && let Some(params) = extract_ts_callable_params(value)
    {
      let name = extract_static_property_name(&it.key, "property");
      let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
      check_ts_bool_params(self.path, line, &name, params, self.diagnostics);
    }
    walk::walk_property_definition(self, it);
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if !self.is_test {
      check_return_type_tuple(self.path, self.source, it.return_type.as_deref(), self.diagnostics);
      if self.fn_body_depth > 0
        && it.body.is_some()
        && let Some(id) = &it.id
      {
        let line = line_number_at_offset(self.source, usize::try_from(it.span.start).unwrap_or(0));
        self.diagnostics.push(Diagnostic::error(
          self.path,
          line,
          RULE_NO_NESTED_NAMED_FNS,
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
      check_return_type_tuple(self.path, self.source, it.return_type.as_deref(), self.diagnostics);
    }
    self.fn_body_depth += 1;
    walk::walk_arrow_function_expression(self, it);
    self.fn_body_depth -= 1;
  }
}

fn check_return_type_tuple(
  path: &RepoPath,
  source: &str,
  return_type: Option<&TSTypeAnnotation<'_>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if let Some(annotation) = return_type
    && contains_homogeneous_tuple(&annotation.type_annotation, source)
  {
    let line = line_number_at_offset(source, usize::try_from(annotation.span.start).unwrap_or(0));
    diagnostics.push(Diagnostic::error(
      path,
      line,
      "ts-no-homogeneous-tuple",
      "Homogeneous positional tuple return type; return a named `readonly` object instead.",
    ));
  }
}

fn contains_homogeneous_tuple(ts_type: &TSType<'_>, source: &str) -> bool {
  match ts_type {
    TSType::TSTupleType(tuple) => {
      if tuple.element_types.len() < 2 {
        return false;
      }
      let mut tags = Vec::with_capacity(tuple.element_types.len());
      for element in &tuple.element_types {
        if matches!(element, TSTupleElement::TSNamedTupleMember(_)) {
          return false;
        }
        let span = element.span();
        let s = usize::try_from(span.start).unwrap_or(0);
        let e = usize::try_from(span.end).unwrap_or(0).min(source.len());
        tags.push(source[s.min(e)..e].trim());
      }
      tags.windows(2).all(|pair| pair[0] == pair[1])
    }
    TSType::TSUnionType(union_type) => {
      union_type.types.iter().any(|member| contains_homogeneous_tuple(member, source))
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

fn is_double_unknown_cast(expression: &Expression<'_>) -> bool {
  match expression {
    Expression::ParenthesizedExpression(paren) => is_double_unknown_cast(&paren.expression),
    Expression::TSAsExpression(inner) => {
      matches!(inner.type_annotation, TSType::TSUnknownKeyword(_))
    }
    _ => false,
  }
}

fn check_exported_ts_bool_params(
  path: &RepoPath,
  source: &str,
  statements: &[Statement<'_>],
  diagnostics: &mut Vec<Diagnostic>,
) {
  for statement in statements {
    let Some(module_declaration) = statement.as_module_declaration() else {
      continue;
    };
    match module_declaration {
      ModuleDeclaration::ExportDeclaration(exp) => match &exp.declaration {
        Declaration::FunctionDeclaration(function) => {
          let name = function.id.as_ref().map_or("export", |id| id.name.as_str());
          let line =
            line_number_at_offset(source, usize::try_from(function.span.start).unwrap_or(0));
          check_ts_bool_params(path, line, name, &function.params, diagnostics);
        }
        Declaration::VariableDeclaration(variable_declaration) => {
          let line = line_number_at_offset(
            source,
            usize::try_from(variable_declaration.span.start).unwrap_or(0),
          );
          for declarator in &variable_declaration.declarations {
            if let Some(init) = &declarator.init
              && let Some(params) = extract_ts_callable_params(init)
            {
              let name =
                declarator.id.get_binding_identifier().map_or("export", |id| id.name.as_str());
              check_ts_bool_params(path, line, name, params, diagnostics);
            }
          }
        }
        _ => {}
      },
      ModuleDeclaration::ExportDefaultDeclaration(default_export) => {
        let line =
          line_number_at_offset(source, usize::try_from(default_export.span.start).unwrap_or(0));
        match &default_export.declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
            check_ts_bool_params(path, line, "default", &function.params, diagnostics);
          }
          _ => {
            if let Some(expression) = default_export.declaration.as_expression()
              && let Some(params) = extract_ts_callable_params(expression)
            {
              check_ts_bool_params(path, line, "default", params, diagnostics);
            }
          }
        }
      }
      _ => {}
    }
  }
}

fn extract_ts_callable_params<'a, 'b>(
  expression: &'b Expression<'a>,
) -> Option<&'b FormalParameters<'a>> {
  match unwrap_type_expression(expression) {
    Expression::ArrowFunctionExpression(arrow) => Some(&arrow.params),
    Expression::FunctionExpression(function) => Some(&function.params),
    _ => None,
  }
}

const fn is_public_ts_method(method: &MethodDefinition<'_>) -> bool {
  !matches!(method.key, PropertyKey::PrivateIdentifier(_))
    && !matches!(method.accessibility, Some(TSAccessibility::Private | TSAccessibility::Protected))
    && matches!(method.kind, MethodDefinitionKind::Method | MethodDefinitionKind::Constructor)
}

fn check_ts_bool_params(
  path: &RepoPath,
  line: usize,
  name: &str,
  params: &FormalParameters<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let bool_count = params.items.iter().filter(|param| is_ts_boolean_param(param)).count();
  if bool_count >= 2 {
    diagnostics.push(Diagnostic::error(
      path,
      line,
      RULE_NO_AMBIGUOUS_BOOL_PARAMS,
      format!(
        "Public TypeScript signature '{name}' has {bool_count} positional `boolean` parameters; pass a named `readonly` options object instead."
      ),
    ));
  }
}

fn extract_static_property_name(key: &PropertyKey<'_>, fallback: &str) -> String {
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

fn is_ts_boolean_type(ts_type: &TSType<'_>) -> bool {
  match ts_type {
    TSType::TSBooleanKeyword(_) => true,
    TSType::TSParenthesizedType(paren) => is_ts_boolean_type(&paren.type_annotation),
    _ => false,
  }
}

#[cfg(test)]
#[path = "hygiene_test.rs"]
mod tests;
