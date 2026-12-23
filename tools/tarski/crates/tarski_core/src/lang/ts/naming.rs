//! Single-parse TypeScript `identifier-subword` AST visitor checking repo-owned declarations,
//! class members (including `#private` slots), type signatures, bindings, and aliased
//! imports/exports.

use oxc_ast::ast::{
  AccessorProperty,
  BindingIdentifier,
  ExportAllDeclaration,
  ExportSpecifier,
  ImportDeclarationSpecifier,
  MethodDefinition,
  MethodDefinitionKind,
  ModuleExportName,
  Program,
  PropertyDefinition,
  PropertyKey,
  TSEnumMember,
  TSEnumMemberName,
  TSMethodSignature,
  TSPropertySignature,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;

use super::queries::span_to_byte_span;
use crate::config::{TarskiConfig, line_number_at_offset};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::naming::CompiledNamingPolicy;

pub(super) fn check(
  path: &RepoPath,
  source: &str,
  program: &Program<'_>,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(policy) = CompiledNamingPolicy::for_path(&config.naming, path) else {
    return;
  };
  let mut visitor = TsNamingVisitor { source, policy, diagnostics };
  visitor.visit_program(program);
}

struct TsNamingVisitor<'a> {
  source: &'a str,
  policy: CompiledNamingPolicy<'a>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl TsNamingVisitor<'_> {
  fn check_member_key(&mut self, key: &PropertyKey<'_>) {
    match key {
      PropertyKey::StaticIdentifier(identifier) => {
        self.check_name(identifier.name.as_str(), identifier.span);
      }
      PropertyKey::PrivateIdentifier(identifier) => {
        self.check_name(identifier.name.as_str(), identifier.span);
      }
      _ => {}
    }
  }

  fn check_name(&mut self, identifier: &str, span: Span) {
    let byte_span = span_to_byte_span(span, self.source.len());
    let line = line_number_at_offset(self.source, byte_span.start());
    self.policy.check_identifier(line, Some(byte_span), identifier, self.diagnostics);
  }
}

impl<'a> Visit<'a> for TsNamingVisitor<'_> {
  fn visit_binding_identifier(&mut self, node: &BindingIdentifier<'a>) {
    self.check_name(node.name.as_str(), node.span);
  }

  fn visit_ts_enum_member(&mut self, node: &TSEnumMember<'a>) {
    match &node.id {
      TSEnumMemberName::Identifier(identifier) => {
        self.check_name(identifier.name.as_str(), identifier.span);
      }
      TSEnumMemberName::String(literal) => {
        if let Some(text) = literal.value.as_str() {
          self.check_name(text, literal.span);
        }
      }
      _ => {}
    }
    walk::walk_ts_enum_member(self, node);
  }

  fn visit_ts_method_signature(&mut self, node: &TSMethodSignature<'a>) {
    self.check_member_key(&node.key);
    walk::walk_ts_method_signature(self, node);
  }

  fn visit_ts_property_signature(&mut self, node: &TSPropertySignature<'a>) {
    self.check_member_key(&node.key);
    walk::walk_ts_property_signature(self, node);
  }

  fn visit_method_definition(&mut self, node: &MethodDefinition<'a>) {
    if node.kind != MethodDefinitionKind::Constructor {
      self.check_member_key(&node.key);
    }
    walk::walk_method_definition(self, node);
  }

  fn visit_property_definition(&mut self, node: &PropertyDefinition<'a>) {
    self.check_member_key(&node.key);
    walk::walk_property_definition(self, node);
  }

  fn visit_accessor_property(&mut self, node: &AccessorProperty<'a>) {
    self.check_member_key(&node.key);
    walk::walk_accessor_property(self, node);
  }

  fn visit_import_declaration_specifier(&mut self, node: &ImportDeclarationSpecifier<'a>) {
    match node {
      ImportDeclarationSpecifier::ImportSpecifier(specifier) => {
        if specifier.local.name.as_str() != specifier.imported.name().as_str() {
          self.check_name(specifier.local.name.as_str(), specifier.local.span);
        }
      }
      ImportDeclarationSpecifier::ImportDefaultSpecifier(specifier) => {
        self.check_name(specifier.local.name.as_str(), specifier.local.span);
      }
      ImportDeclarationSpecifier::ImportNamespaceSpecifier(specifier) => {
        self.check_name(specifier.local.name.as_str(), specifier.local.span);
      }
    }
  }

  fn visit_export_specifier(&mut self, node: &ExportSpecifier<'a>) {
    if let ModuleExportName::IdentifierName(identifier) = &node.exported
      && identifier.name.as_str() != node.local.name().as_str()
    {
      self.check_name(identifier.name.as_str(), identifier.span);
    }
    walk::walk_export_specifier(self, node);
  }

  fn visit_export_all_declaration(&mut self, node: &ExportAllDeclaration<'a>) {
    if let Some(ModuleExportName::IdentifierName(identifier)) = &node.exported {
      self.check_name(identifier.name.as_str(), identifier.span);
    }
    walk::walk_export_all_declaration(self, node);
  }
}

#[cfg(test)]
#[path = "naming_test.rs"]
mod tests;
