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

use super::queries::{as_member_expr, ts_diag, unwrap_chain_ident};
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
  rel: &RepoPath,
  source: &str,
  program: &Program<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  let mut assert_names = BTreeSet::from(["assert".to_owned()]);
  let mut assert_namespaces = BTreeSet::new();

  for stmt in &program.body {
    if let Some(ModuleDeclaration::ImportDeclaration(imp)) = stmt.as_module_declaration() {
      track_assert_import(imp, &mut assert_names, &mut assert_namespaces);
    }
  }

  let mut visitor = AssertVisitor { rel, source, assert_names, assert_namespaces, diags };
  visitor.visit_program(program);
}

fn track_assert_import(
  imp: &ImportDeclaration<'_>,
  assert_names: &mut BTreeSet<String>,
  assert_namespaces: &mut BTreeSet<String>,
) {
  let Some(src) = imp.source.value.as_str() else {
    return;
  };
  let is_project_assert = src == "assert.ts" || src.ends_with("/assert.ts");
  let Some(specifiers) = &imp.specifiers else {
    return;
  };
  for spec in specifiers {
    match spec {
      ImportDeclarationSpecifier::ImportDefaultSpecifier(def) => {
        if !is_project_assert {
          assert_names.remove(def.local.name.as_str());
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
  rel: &'a RepoPath,
  source: &'a str,
  assert_names: BTreeSet<String>,
  assert_namespaces: BTreeSet<String>,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for AssertVisitor<'_> {
  fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
    if self.is_assert_call(&it.callee) {
      for arg in &it.arguments {
        let mut finder = SideEffectFinder { found: None };
        finder.visit_argument(arg);
        if let Some(span) = finder.found {
          self.diags.push(ts_diag(
            self.rel,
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
    if let Some(ident) = unwrap_chain_ident(callee) {
      return self.assert_names.contains(ident);
    }
    if let Some(MemberExpression::StaticMemberExpression(static_m)) = as_member_expr(callee)
      && let Some(obj) = unwrap_chain_ident(&static_m.object)
    {
      return self.assert_namespaces.contains(obj) && static_m.property.name == "assert";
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
  let Some(MemberExpression::StaticMemberExpression(member)) = as_member_expr(&call.callee) else {
    return false;
  };
  let Expression::Identifier(obj) = &member.object else {
    return false;
  };
  let qualified = format!("{}.{}", obj.name, member.property.name);
  PURE_STATIC_PREDICATES.binary_search(&qualified.as_str()).is_ok()
}

#[cfg(test)]
#[path = "no_side_effect_assert_test.rs"]
mod tests;
