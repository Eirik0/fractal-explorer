//! `ts-identifier-case`: enforce `strictCamelCase`, word-cased `PascalCase`, and `UPPER_CASE`
//! naming conventions across declarations, type parameters, imports, parameters, and members.

use oxc_ast::ast::{
  AccessorProperty,
  ArrowFunctionExpression,
  CatchClause,
  Class,
  Declaration,
  Expression,
  FormalParameters,
  Function,
  ImportDeclarationSpecifier,
  MethodDefinition,
  MethodDefinitionKind,
  ModuleDeclaration,
  ObjectProperty,
  Program,
  PropertyDefinition,
  PropertyKey,
  TSCallSignatureDeclaration,
  TSConstructSignatureDeclaration,
  TSConstructorType,
  TSFunctionType,
  TSInterfaceDeclaration,
  TSMethodSignature,
  TSPropertySignature,
  TSTypeAliasDeclaration,
  TSTypeParameter,
  VariableDeclaration,
  VariableDeclarationKind,
  VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;
use oxc_syntax::scope::ScopeFlags;

use super::queries::{
  collect_binding_identifiers,
  is_primitive_literal_initializer,
  is_strict_camel_case,
  is_strict_pascal_case,
  is_type_parameter_pascal_case,
  is_upper_case,
  property_key_name,
  ts_diagnostic,
  unwrap_type_expression,
};
use crate::diagnostics::{Diagnostic, RepoPath};

const RULE: &str = "ts-identifier-case";

#[derive(Clone, Copy)]
enum DeclaratorKind {
  FunctionConst,
  PrimitiveConst,
  TopLevelConst,
  Variable,
}

/// Run `ts-identifier-case` across `program`.
pub(super) fn check(
  path: &RepoPath,
  source: &str,
  program: &Program<'_>,
  allow_object_property_keys: bool,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut top_level_const_spans = std::collections::BTreeSet::new();
  for statement in &program.body {
    let variable_declaration = match statement.as_module_declaration() {
      Some(ModuleDeclaration::ExportDeclaration(exp)) => match &exp.declaration {
        Declaration::VariableDeclaration(v) => Some(v.as_ref()),
        _ => None,
      },
      _ => match statement.as_declaration() {
        Some(Declaration::VariableDeclaration(v)) => Some(v.as_ref()),
        _ => None,
      },
    };
    if let Some(v) = variable_declaration
      && v.kind == VariableDeclarationKind::Const
    {
      for declarator in &v.declarations {
        top_level_const_spans.insert(declarator.span);
      }
    }
  }

  let mut visitor = IdentifierCaseVisitor {
    path,
    source,
    allow_object_property_keys,
    top_level_const_spans,
    diagnostics,
  };
  visitor.visit_program(program);
}

struct IdentifierCaseVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  allow_object_property_keys: bool,
  top_level_const_spans: std::collections::BTreeSet<Span>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for IdentifierCaseVisitor<'_> {
  fn visit_class(&mut self, it: &Class<'a>) {
    if let Some(id) = &it.id {
      self.check_type_like(id.name.as_str(), id.span);
    }
    walk::walk_class(self, it);
  }

  fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
    self.check_type_like(it.id.name.as_str(), it.id.span);
    walk::walk_ts_interface_declaration(self, it);
  }

  fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
    self.check_type_like(it.id.name.as_str(), it.id.span);
    walk::walk_ts_type_alias_declaration(self, it);
  }

  fn visit_ts_type_parameter(&mut self, it: &TSTypeParameter<'a>) {
    let name = it.name.name.as_str();
    if !is_type_parameter_pascal_case(name) {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        it.name.span,
        RULE,
        format!("Type parameter '{name}' must use strict PascalCase (e.g., 'T' or 'TValue')."),
      ));
    }
    walk::walk_ts_type_parameter(self, it);
  }

  fn visit_import_declaration_specifier(&mut self, it: &ImportDeclarationSpecifier<'a>) {
    let local = it.local();
    let name = local.name.as_str();
    if !is_strict_camel_case(name) && !is_strict_pascal_case(name) && !is_upper_case(name) {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        local.span,
        RULE,
        format!("Import '{name}' must use strictCamelCase, PascalCase, or UPPER_CASE."),
      ));
    }
    walk::walk_import_declaration_specifier(self, it);
  }

  fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
    if let Some(id) = &it.id
      && !is_strict_camel_case(id.name.as_str())
    {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        id.span,
        RULE,
        format!("Function '{}' must use strictCamelCase.", id.name),
      ));
    }
    self.check_formal_params(&it.params);
    walk::walk_function(self, it, flags);
  }

  fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
    self.check_formal_params(&it.params);
    walk::walk_arrow_function_expression(self, it);
  }

  fn visit_ts_call_signature_declaration(&mut self, it: &TSCallSignatureDeclaration<'a>) {
    self.check_formal_params(&it.params);
    walk::walk_ts_call_signature_declaration(self, it);
  }

  fn visit_ts_construct_signature_declaration(&mut self, it: &TSConstructSignatureDeclaration<'a>) {
    self.check_formal_params(&it.params);
    walk::walk_ts_construct_signature_declaration(self, it);
  }

  fn visit_ts_constructor_type(&mut self, it: &TSConstructorType<'a>) {
    self.check_formal_params(&it.params);
    walk::walk_ts_constructor_type(self, it);
  }

  fn visit_ts_function_type(&mut self, it: &TSFunctionType<'a>) {
    self.check_formal_params(&it.params);
    walk::walk_ts_function_type(self, it);
  }

  fn visit_ts_method_signature(&mut self, it: &TSMethodSignature<'a>) {
    self.check_member_key(&it.key);
    self.check_formal_params(&it.params);
    walk::walk_ts_method_signature(self, it);
  }

  fn visit_ts_property_signature(&mut self, it: &TSPropertySignature<'a>) {
    self.check_member_key(&it.key);
    walk::walk_ts_property_signature(self, it);
  }

  fn visit_catch_clause(&mut self, it: &CatchClause<'a>) {
    if let Some(param) = &it.param {
      let mut names = Vec::new();
      collect_binding_identifiers(&param.pattern, &mut names);
      self.check_param_names(&names);
    }
    walk::walk_catch_clause(self, it);
  }

  fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
    if it.kind != MethodDefinitionKind::Constructor {
      self.check_member_key(&it.key);
    }
    walk::walk_method_definition(self, it);
  }

  fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
    self.check_member_key(&it.key);
    walk::walk_property_definition(self, it);
  }

  fn visit_accessor_property(&mut self, it: &AccessorProperty<'a>) {
    self.check_member_key(&it.key);
    walk::walk_accessor_property(self, it);
  }

  fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
    if !self.allow_object_property_keys
      && !matches!(
        it.key,
        PropertyKey::StaticStringLiteral(_)
          | PropertyKey::StaticNumericLiteral(_)
          | PropertyKey::StaticBigIntLiteral(_)
      )
    {
      self.check_member_key(&it.key);
    }
    walk::walk_object_property(self, it);
  }

  fn visit_variable_declaration(&mut self, it: &VariableDeclaration<'a>) {
    for declarator in &it.declarations {
      self.check_declarator(declarator);
    }
    walk::walk_variable_declaration(self, it);
  }
}

impl IdentifierCaseVisitor<'_> {
  fn check_type_like(&mut self, name: &str, span: Span) {
    if !is_strict_pascal_case(name) {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        span,
        RULE,
        format!(
          "Type or class '{name}' must use strict PascalCase without underscores or uppercase acronyms."
        ),
      ));
    }
  }

  fn check_formal_params(&mut self, params: &FormalParameters<'_>) {
    let mut names = Vec::new();
    for item in &params.items {
      collect_binding_identifiers(&item.pattern, &mut names);
    }
    if let Some(rest) = &params.rest {
      collect_binding_identifiers(&rest.rest.argument, &mut names);
    }
    self.check_param_names(&names);
  }

  fn check_param_names(&mut self, names: &[(&str, Span)]) {
    for &(raw_name, span) in names {
      if raw_name == "_" {
        continue;
      }
      let stripped = raw_name.strip_prefix('_').unwrap_or(raw_name);
      if !is_strict_camel_case(stripped) {
        self.diagnostics.push(ts_diagnostic(
          self.path,
          self.source,
          span,
          RULE,
          format!(
            "Parameter '{raw_name}' must use strictCamelCase (with an optional single leading '_')."
          ),
        ));
      }
    }
  }

  fn check_member_key(&mut self, key: &PropertyKey<'_>) {
    let Some((raw_name, span)) = property_key_name(key) else {
      return;
    };
    if !is_strict_camel_case(&raw_name) {
      self.diagnostics.push(ts_diagnostic(
        self.path,
        self.source,
        span,
        RULE,
        format!("Member '{raw_name}' must use strictCamelCase."),
      ));
    }
  }

  fn check_declarator(&mut self, declarator: &VariableDeclarator<'_>) {
    let is_top_const = self.top_level_const_spans.contains(&declarator.span);
    let kind = classify_declarator(declarator, is_top_const);
    let mut names = Vec::new();
    collect_binding_identifiers(&declarator.id, &mut names);
    for (raw_name, span) in names {
      if raw_name == "_" {
        continue;
      }
      let stripped = raw_name.strip_prefix('_').unwrap_or(raw_name);
      if let Some(message) = declarator_violation_message(raw_name, stripped, kind) {
        self.diagnostics.push(ts_diagnostic(self.path, self.source, span, RULE, message));
      }
    }
  }
}

fn classify_declarator(declarator: &VariableDeclarator<'_>, is_top_const: bool) -> DeclaratorKind {
  if !is_top_const {
    return DeclaratorKind::Variable;
  }
  if matches!(declarator.id, oxc_ast::ast::BindingPattern::BindingIdentifier(_))
    && declarator.init.as_ref().is_some_and(is_primitive_literal_initializer)
  {
    return DeclaratorKind::PrimitiveConst;
  }
  if let Some(init) = &declarator.init
    && matches!(
      unwrap_type_expression(init),
      Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_)
    )
  {
    return DeclaratorKind::FunctionConst;
  }
  DeclaratorKind::TopLevelConst
}

fn declarator_violation_message(
  raw_name: &str,
  stripped: &str,
  kind: DeclaratorKind,
) -> Option<String> {
  match kind {
    DeclaratorKind::PrimitiveConst => (!is_upper_case(stripped))
      .then(|| format!("Top-level primitive constant '{raw_name}' must use UPPER_CASE.")),
    DeclaratorKind::FunctionConst => (!is_strict_camel_case(stripped))
      .then(|| format!("Top-level function constant '{raw_name}' must use strictCamelCase.")),
    DeclaratorKind::TopLevelConst => (!is_strict_camel_case(stripped) && !is_upper_case(stripped))
      .then(|| format!("Top-level constant '{raw_name}' must use strictCamelCase or UPPER_CASE.")),
    DeclaratorKind::Variable => (!is_strict_camel_case(stripped)).then(|| {
      format!(
        "Variable '{raw_name}' must use strictCamelCase (with an optional single leading '_')."
      )
    }),
  }
}

#[cfg(test)]
#[path = "identifier_case_test.rs"]
mod tests;
