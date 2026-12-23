//! `ts-no-side-effect-assert`: forbid calls and mutations inside `assert(...)` because Terser
//! strips `assert()` calls in production builds.

use std::collections::BTreeSet;

use oxc_ast::ast::{
  AssignmentExpression,
  AwaitExpression,
  CallExpression,
  Expression,
  ImportDeclaration,
  ImportDeclarationSpecifier,
  MemberExpression,
  ModuleDeclaration,
  NewExpression,
  Program,
  TaggedTemplateExpression,
  UnaryExpression,
  UnaryOperator,
  UpdateExpression,
  YieldExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;

use super::queries::{as_member_expression, ts_diagnostic, unwrap_chain_identifier};
use crate::diagnostics::{Diagnostic, RepoPath};

const RULE: &str = "ts-no-side-effect-assert";

const PURE_STATIC_PREDICATES: &[&str] = &[
  "Array.isArray",
  "Number.isFinite",
  "Number.isInteger",
  "Number.isNaN",
  "Number.isSafeInteger",
  "Object.is",
];

/// Run `ts-no-side-effect-assert` across `program`.
pub(super) fn check(
  path: &RepoPath,
  source: &str,
  program: &Program<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut assert_names = BTreeSet::from(["assert".to_owned()]);
  let mut assert_namespaces = BTreeSet::new();

  for statement in &program.body {
    if let Some(ModuleDeclaration::ImportDeclaration(import_declaration)) =
      statement.as_module_declaration()
    {
      track_assert_import(import_declaration, &mut assert_names, &mut assert_namespaces);
    }
  }

  let mut visitor = AssertVisitor { path, source, assert_names, assert_namespaces, diagnostics };
  visitor.visit_program(program);
}

fn track_assert_import(
  import_declaration: &ImportDeclaration<'_>,
  assert_names: &mut BTreeSet<String>,
  assert_namespaces: &mut BTreeSet<String>,
) {
  let Some(source) = import_declaration.source.value.as_str() else {
    return;
  };
  let is_project_assert = source == "assert.ts" || source.ends_with("/assert.ts");
  let Some(specifiers) = &import_declaration.specifiers else {
    return;
  };
  for spec in specifiers {
    match spec {
      ImportDeclarationSpecifier::ImportDefaultSpecifier(default_specifier) => {
        if !is_project_assert {
          assert_names.remove(default_specifier.local.name.as_str());
        }
      }
      ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
        if is_project_assert {
          assert_namespaces.insert(ns.local.name.to_string());
        } else {
          assert_names.remove(ns.local.name.as_str());
        }
      }
      ImportDeclarationSpecifier::ImportSpecifier(named) => {
        if !is_project_assert {
          assert_names.remove(named.local.name.as_str());
        } else if named.imported.name() == "assert" {
          assert_names.insert(named.local.name.to_string());
        }
      }
    }
  }
}

struct AssertVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  assert_names: BTreeSet<String>,
  assert_namespaces: BTreeSet<String>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for AssertVisitor<'_> {
  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if self.is_assert_call(&it.callee) {
      for arg in &it.arguments {
        let mut finder = SideEffectFinder { found: None };
        finder.visit_argument(arg);
        if let Some(span) = finder.found {
          self.diagnostics.push(ts_diagnostic(
            self.path,
            self.source,
            span,
            RULE,
            "Side-effecting expressions are forbidden inside assert(...) because assert calls are stripped from production builds; bind to a variable first.".to_owned(),
          ));
        }
      }
    }
    walk::walk_call_expression(self, it);
  }
}

impl AssertVisitor<'_> {
  fn is_assert_call(&self, callee: &Expression<'_>) -> bool {
    if let Some(identifier) = unwrap_chain_identifier(callee) {
      return self.assert_names.contains(identifier);
    }
    if let Some(MemberExpression::StaticMemberExpression(static_m)) = as_member_expression(callee)
      && let Some(object_name) = unwrap_chain_identifier(&static_m.object)
    {
      return self.assert_namespaces.contains(object_name) && static_m.property.name == "assert";
    }
    false
  }
}

struct SideEffectFinder {
  found: Option<Span>,
}

impl<'a> Visit<'a> for SideEffectFinder {
  fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
    self.record(it.span);
  }

  fn visit_await_expression(&mut self, it: &AwaitExpression<'a>) {
    self.record(it.span);
  }

  fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
    self.record(it.span);
  }

  fn visit_tagged_template_expression(&mut self, it: &TaggedTemplateExpression<'a>) {
    self.record(it.span);
  }

  fn visit_update_expression(&mut self, it: &UpdateExpression<'a>) {
    self.record(it.span);
  }

  fn visit_yield_expression(&mut self, it: &YieldExpression<'a>) {
    self.record(it.span);
  }

  fn visit_unary_expression(&mut self, it: &UnaryExpression<'a>) {
    if it.operator == UnaryOperator::Delete {
      self.record(it.span);
      return;
    }
    if self.found.is_none() {
      walk::walk_unary_expression(self, it);
    }
  }

  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if !is_pure_static_predicate_call(it) {
      self.record(it.span);
      return;
    }
    if self.found.is_none() {
      walk::walk_call_expression(self, it);
    }
  }
}

impl SideEffectFinder {
  const fn record(&mut self, span: Span) {
    if self.found.is_none() {
      self.found = Some(span);
    }
  }
}

fn is_pure_static_predicate_call(call: &CallExpression<'_>) -> bool {
  let Some(MemberExpression::StaticMemberExpression(member)) = as_member_expression(&call.callee)
  else {
    return false;
  };
  let Expression::Identifier(object_identifier) = &member.object else {
    return false;
  };
  let qualified = format!("{}.{}", object_identifier.name, member.property.name);
  PURE_STATIC_PREDICATES.binary_search(&qualified.as_str()).is_ok()
}

#[cfg(test)]
#[path = "no_side_effect_assert_test.rs"]
mod tests;
