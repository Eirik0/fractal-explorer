//! `ts-pure-api-contract`: enforce runtime-free deep-`readonly` `*_api.ts` contracts and typed FFI
//! sink payloads (`postMessage`, `structuredClone`, `JSON.stringify`).

use std::collections::BTreeSet;

use oxc_ast::ast::{
  Argument,
  CallExpression,
  Declaration,
  ExportFromDeclaration,
  ExportNamedDeclaration,
  Expression,
  ImportDeclaration,
  ImportDeclarationSpecifier,
  ImportOrExportKind,
  MemberExpression,
  ModuleDeclaration,
  Program,
  Statement,
  TSArrayType,
  TSCallSignatureDeclaration,
  TSConstructSignatureDeclaration,
  TSConstructorType,
  TSFunctionType,
  TSIndexSignature,
  TSMethodSignature,
  TSPropertySignature,
  TSTupleType,
  TSType,
  TSTypeName,
  TSTypeOperator,
  TSTypeOperatorOperator,
  TSTypeReference,
  VariableDeclaration,
  VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use super::queries::{
  as_member_expr,
  is_primitive_literal_initializer,
  member_property_name,
  property_key_name,
  ts_diag,
  unwrap_chain_ident,
};
use crate::diagnostics::{Diagnostic, RepoPath};

const RULE: &str = "ts-pure-api-contract";

const DIRECT_FFI_SINKS: &[&str] = &["postMessage", "structuredClone"];
const MUTABLE_COLLECTION_TYPES: &[&str] = &["Array", "Map", "Set"];

/// Run `ts-pure-api-contract` in either `"contract"` (`*_api.ts`) or `"consumer"` mode.
pub(super) fn check(
  rel: &RepoPath,
  source: &str,
  program: &Program<'_>,
  is_contract_file: bool,
  diags: &mut Vec<Diagnostic>,
) {
  if !is_contract_file {
    let mut consumer = FfiConsumerVisitor { rel, source, diags };
    consumer.visit_program(program);
    return;
  }

  for stmt in &program.body {
    if !is_allowed_contract_statement(stmt) {
      diags.push(ts_diag(
        rel,
        source,
        stmt.span(),
        RULE,
        "Pure *_api.ts contracts may contain only type-only imports, deep-readonly type/interface declarations, and exported primitive-literal constants.".to_owned(),
      ));
    }
  }

  let mut visitor = ContractVisitor { rel, source, readonly_wrapped_spans: BTreeSet::new(), diags };
  visitor.visit_program(program);
}

struct FfiConsumerVisitor<'a> {
  rel: &'a RepoPath,
  source: &'a str,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for FfiConsumerVisitor<'_> {
  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if let Some(callee_name) = untyped_ffi_callee_name(&it.callee)
      && let Some(Argument::ObjectExpression(obj)) = it.arguments.first()
    {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        obj.span,
        RULE,
        format!(
          "Inline object literal passed to '{callee_name}' bypasses *_api.ts contract checks; bind to an explicitly typed variable or call a typed transport helper."
        ),
      ));
    }
    walk::walk_call_expression(self, it);
  }
}

fn untyped_ffi_callee_name(callee: &Expression<'_>) -> Option<&'static str> {
  if let Some(name) = unwrap_chain_ident(callee) {
    return DIRECT_FFI_SINKS.iter().copied().find(|&sink| sink == name);
  }
  let MemberExpression::StaticMemberExpression(member) = as_member_expr(callee)? else {
    return None;
  };
  let prop = member.property.name.as_str();
  if let Some(&sink) = DIRECT_FFI_SINKS.iter().find(|&&s| s == prop) {
    return Some(sink);
  }
  if prop == "stringify" && is_json_receiver(&member.object) {
    return Some("JSON.stringify");
  }
  None
}

fn is_json_receiver(expr: &Expression<'_>) -> bool {
  if unwrap_chain_ident(expr) == Some("JSON") {
    return true;
  }
  as_member_expr(expr).is_some_and(|m| {
    matches!(m, MemberExpression::StaticMemberExpression(_))
      && member_property_name(m) == Some("JSON")
  })
}

struct ContractVisitor<'a> {
  rel: &'a RepoPath,
  source: &'a str,
  readonly_wrapped_spans: BTreeSet<Span>,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for ContractVisitor<'_> {
  fn visit_ts_property_signature(&mut self, it: &TSPropertySignature<'a>) {
    let key_info = property_key_name(&it.key);
    let label = key_info.as_ref().map_or("<computed>", |(name, _)| name.as_str());
    let span = key_info.as_ref().map_or(it.span, |(_, s)| *s);

    if label.ends_with('_') {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        span,
        RULE,
        format!("API property '{label}' must not end with a trailing underscore ('_')."),
      ));
    }
    if !it.readonly {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        span,
        RULE,
        format!("API property '{label}' must be marked 'readonly'."),
      ));
    }
    walk::walk_ts_property_signature(self, it);
  }

  fn visit_ts_index_signature(&mut self, it: &TSIndexSignature<'a>) {
    if !it.readonly {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        it.span,
        RULE,
        "API index signature must be marked 'readonly'.".to_owned(),
      ));
    }
    walk::walk_ts_index_signature(self, it);
  }

  fn visit_ts_call_signature_declaration(&mut self, it: &TSCallSignatureDeclaration<'a>) {
    self.report_callable(it.span);
    walk::walk_ts_call_signature_declaration(self, it);
  }

  fn visit_ts_construct_signature_declaration(&mut self, it: &TSConstructSignatureDeclaration<'a>) {
    self.report_callable(it.span);
    walk::walk_ts_construct_signature_declaration(self, it);
  }

  fn visit_ts_constructor_type(&mut self, it: &TSConstructorType<'a>) {
    self.report_callable(it.span);
    walk::walk_ts_constructor_type(self, it);
  }

  fn visit_ts_function_type(&mut self, it: &TSFunctionType<'a>) {
    self.report_callable(it.span);
    walk::walk_ts_function_type(self, it);
  }

  fn visit_ts_method_signature(&mut self, it: &TSMethodSignature<'a>) {
    self.report_callable(it.span);
    walk::walk_ts_method_signature(self, it);
  }

  fn visit_ts_type_operator(&mut self, it: &TSTypeOperator<'a>) {
    if it.operator == TSTypeOperatorOperator::Readonly
      && matches!(it.type_annotation, TSType::TSArrayType(_) | TSType::TSTupleType(_))
    {
      self.readonly_wrapped_spans.insert(it.type_annotation.span());
    }
    walk::walk_ts_type_operator(self, it);
  }

  fn visit_ts_array_type(&mut self, it: &TSArrayType<'a>) {
    if !self.readonly_wrapped_spans.contains(&it.span) {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        it.span,
        RULE,
        "API array types must be marked 'readonly' (use 'readonly T[]').".to_owned(),
      ));
    }
    walk::walk_ts_array_type(self, it);
  }

  fn visit_ts_tuple_type(&mut self, it: &TSTupleType<'a>) {
    if !self.readonly_wrapped_spans.contains(&it.span) {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        it.span,
        RULE,
        "API tuple types must be marked 'readonly' (use 'readonly [...]').".to_owned(),
      ));
    }
    walk::walk_ts_tuple_type(self, it);
  }

  fn visit_ts_type_reference(&mut self, it: &TSTypeReference<'a>) {
    if let TSTypeName::IdentifierReference(ident) = &it.type_name
      && MUTABLE_COLLECTION_TYPES.binary_search(&ident.name.as_str()).is_ok()
    {
      self.diags.push(ts_diag(
        self.rel,
        self.source,
        it.span,
        RULE,
        format!(
          "Mutable '{}' collection type is forbidden in *_api.ts contracts; use 'readonly T[]', 'ReadonlyMap', or 'ReadonlySet'.",
          ident.name
        ),
      ));
    }
    walk::walk_ts_type_reference(self, it);
  }
}

impl ContractVisitor<'_> {
  fn report_callable(&mut self, span: Span) {
    self.diags.push(ts_diag(
      self.rel,
      self.source,
      span,
      RULE,
      "Callable and constructable type signatures are forbidden in pure data *_api.ts contracts; move callable interfaces to transport or domain modules.".to_owned(),
    ));
  }
}

fn is_allowed_contract_statement(stmt: &Statement<'_>) -> bool {
  if let Some(mod_decl) = stmt.as_module_declaration() {
    return match mod_decl {
      ModuleDeclaration::ImportDeclaration(imp) => is_type_only_import(imp),
      ModuleDeclaration::ExportNamedDeclaration(exp) => is_allowed_contract_named_export(exp),
      ModuleDeclaration::ExportFromDeclaration(exp) => is_allowed_contract_from_export(exp),
      ModuleDeclaration::ExportAllDeclaration(exp) => exp.export_kind == ImportOrExportKind::Type,
      ModuleDeclaration::ExportDeclaration(exp) => is_allowed_contract_decl(&exp.declaration),
      _ => false,
    };
  }
  matches!(
    stmt.as_declaration(),
    Some(Declaration::TSInterfaceDeclaration(_) | Declaration::TSTypeAliasDeclaration(_))
  )
}

fn is_type_only_import(imp: &ImportDeclaration<'_>) -> bool {
  if imp.import_kind == ImportOrExportKind::Type {
    return true;
  }
  let Some(specs) = &imp.specifiers else {
    return false;
  };
  !specs.is_empty()
    && specs.iter().all(|spec| {
      matches!(
        spec,
        ImportDeclarationSpecifier::ImportSpecifier(named)
          if named.import_kind == ImportOrExportKind::Type
      )
    })
}

fn is_allowed_contract_named_export(exp: &ExportNamedDeclaration<'_>) -> bool {
  if exp.export_kind == ImportOrExportKind::Type {
    return true;
  }
  !exp.specifiers.is_empty()
    && exp.specifiers.iter().all(|spec| spec.export_kind == ImportOrExportKind::Type)
}

fn is_allowed_contract_from_export(exp: &ExportFromDeclaration<'_>) -> bool {
  if exp.export_kind == ImportOrExportKind::Type {
    return true;
  }
  !exp.specifiers.is_empty()
    && exp.specifiers.iter().all(|spec| spec.export_kind == ImportOrExportKind::Type)
}

fn is_allowed_contract_decl(decl: &Declaration<'_>) -> bool {
  match decl {
    Declaration::TSInterfaceDeclaration(_) | Declaration::TSTypeAliasDeclaration(_) => true,
    Declaration::VariableDeclaration(var_decl) => is_primitive_const_decl(var_decl),
    _ => false,
  }
}

fn is_primitive_const_decl(var_decl: &VariableDeclaration<'_>) -> bool {
  var_decl.kind == VariableDeclarationKind::Const
    && !var_decl.declarations.is_empty()
    && var_decl.declarations.iter().all(|decl| {
      matches!(decl.id, oxc_ast::ast::BindingPattern::BindingIdentifier(_))
        && decl.init.as_ref().is_some_and(is_primitive_literal_initializer)
    })
}

#[cfg(test)]
#[path = "pure_api_contract_test.rs"]
mod tests;
