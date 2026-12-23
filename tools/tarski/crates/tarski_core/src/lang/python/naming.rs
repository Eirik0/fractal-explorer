//! Single-parse Python 3.15 `identifier-subword` AST visitor checking repo-owned classes,
//! functions, parameters, type parameters, type aliases, bindings, and aliased imports.

use ruff_python_ast::visitor::{
  Visitor,
  walk_comprehension,
  walk_except_handler,
  walk_expr,
  walk_parameters,
  walk_pattern,
  walk_stmt,
  walk_type_param,
};
use ruff_python_ast::{Comprehension, ExceptHandler, Expr, Parameters, Pattern, Stmt, TypeParam};
use ruff_text_size::TextRange;

use super::syntax::line_and_span;
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::naming::CompiledNamingPolicy;

pub(super) fn check_python_naming(
  path: &RepoPath,
  source: &str,
  body: &[Stmt],
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(policy) = CompiledNamingPolicy::for_path(&config.naming, path) else {
    return;
  };
  let mut visitor = PythonNamingVisitor { source, policy, diagnostics };
  for statement in body {
    visitor.visit_stmt(statement);
  }
}

struct PythonNamingVisitor<'a> {
  source: &'a str,
  policy: CompiledNamingPolicy<'a>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl PythonNamingVisitor<'_> {
  fn check_binding_target(&mut self, expression: &Expr) {
    match expression {
      Expr::Name(name) => self.check_identifier(name.id.as_str(), name.range),
      Expr::Tuple(tuple) => {
        for element in &tuple.elts {
          self.check_binding_target(element);
        }
      }
      Expr::List(list) => {
        for element in &list.elts {
          self.check_binding_target(element);
        }
      }
      Expr::Starred(starred) => self.check_binding_target(&starred.value),
      _ => {}
    }
  }

  fn check_identifier(&mut self, name: &str, range: TextRange) {
    if is_dunder_name(name) {
      return;
    }
    let (line, span) = line_and_span(self.source, range);
    self.policy.check_identifier(line, Some(span), name, self.diagnostics);
  }
}

impl<'a> Visitor<'a> for PythonNamingVisitor<'_> {
  fn visit_stmt(&mut self, statement: &'a Stmt) {
    match statement {
      Stmt::ClassDef(class_definition) => {
        self.check_identifier(class_definition.name.as_str(), class_definition.name.range);
      }
      Stmt::FunctionDef(function_definition) => {
        self.check_identifier(function_definition.name.as_str(), function_definition.name.range);
      }
      Stmt::TypeAlias(type_alias) => {
        if let Expr::Name(name) = &*type_alias.name {
          self.check_identifier(name.id.as_str(), name.range);
        }
      }
      Stmt::AnnAssign(annotated) => {
        if let Expr::Name(name) = &*annotated.target {
          self.check_identifier(name.id.as_str(), name.range);
        }
      }
      Stmt::Assign(assign) => {
        for target in &assign.targets {
          self.check_binding_target(target);
        }
      }
      Stmt::For(for_statement) => {
        self.check_binding_target(&for_statement.target);
      }
      Stmt::With(with_statement) => {
        for item in &with_statement.items {
          if let Some(optional_vars) = &item.optional_vars {
            self.check_binding_target(optional_vars);
          }
        }
      }
      Stmt::Import(import_statement) => {
        for alias in &import_statement.names {
          if let Some(asname) = &alias.asname {
            self.check_identifier(asname.as_str(), asname.range);
          }
        }
      }
      Stmt::ImportFrom(import_from) => {
        for alias in &import_from.names {
          if let Some(asname) = &alias.asname {
            self.check_identifier(asname.as_str(), asname.range);
          }
        }
      }
      _ => {}
    }
    walk_stmt(self, statement);
  }

  fn visit_parameters(&mut self, parameters: &'a Parameters) {
    for parameter in
      parameters.posonlyargs.iter().chain(&parameters.args).chain(&parameters.kwonlyargs)
    {
      let name = parameter.name();
      self.check_identifier(name.as_str(), name.range);
    }
    if let Some(vararg) = &parameters.vararg {
      self.check_identifier(vararg.name.as_str(), vararg.name.range);
    }
    if let Some(kwarg) = &parameters.kwarg {
      self.check_identifier(kwarg.name.as_str(), kwarg.name.range);
    }
    walk_parameters(self, parameters);
  }

  fn visit_type_param(&mut self, type_param: &'a TypeParam) {
    match type_param {
      TypeParam::TypeVar(var) => self.check_identifier(var.name.as_str(), var.name.range),
      TypeParam::ParamSpec(spec) => self.check_identifier(spec.name.as_str(), spec.name.range),
      TypeParam::TypeVarTuple(tuple) => {
        self.check_identifier(tuple.name.as_str(), tuple.name.range);
      }
    }
    walk_type_param(self, type_param);
  }

  fn visit_except_handler(&mut self, handler: &'a ExceptHandler) {
    let ExceptHandler::ExceptHandler(except_handler) = handler;
    if let Some(name) = &except_handler.name {
      self.check_identifier(name.as_str(), name.range);
    }
    walk_except_handler(self, handler);
  }

  fn visit_expr(&mut self, expression: &'a Expr) {
    if let Expr::Named(named) = expression {
      self.check_binding_target(&named.target);
    }
    walk_expr(self, expression);
  }

  fn visit_comprehension(&mut self, comprehension: &'a Comprehension) {
    self.check_binding_target(&comprehension.target);
    walk_comprehension(self, comprehension);
  }

  fn visit_pattern(&mut self, pattern: &'a Pattern) {
    match pattern {
      Pattern::MatchAs(match_as) => {
        if let Some(name) = &match_as.name {
          self.check_identifier(name.as_str(), name.range);
        }
      }
      Pattern::MatchStar(match_star) => {
        if let Some(name) = &match_star.name {
          self.check_identifier(name.as_str(), name.range);
        }
      }
      Pattern::MatchMapping(match_mapping) => {
        if let Some(rest) = &match_mapping.rest {
          self.check_identifier(rest.as_str(), rest.range);
        }
      }
      _ => {}
    }
    walk_pattern(self, pattern);
  }
}

fn is_dunder_name(name: &str) -> bool {
  name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

#[cfg(test)]
#[path = "naming_test.rs"]
mod tests;
