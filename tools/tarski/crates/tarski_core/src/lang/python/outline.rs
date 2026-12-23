//! Python 3.15 module and class outline verifier (`py-import-band`, `py-tail-main`,
//! `py-public-first`, `py-constructor-first`, `py-call-stepdown`).

use std::collections::{BTreeMap, BTreeSet};

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{CmpOp, Expr, ExprContext, Stmt, StmtClassDef, StmtFunctionDef};
use ruff_text_size::Ranged;

use super::syntax::{is_docstring_statement, line_and_span, tail_attribute_name};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::rules::ordering::{BandEntry, check_monotonic_bands};
use crate::rules::stepdown::{StepdownNode, check_tiered_call_dag_stepdown};

const CLASS_TIER_INIT: u8 = 0;
const CLASS_TIER_CLASSMETHOD: u8 = 1;
const CLASS_TIER_PUBLIC: u8 = 2;
const CLASS_TIER_PRIVATE: u8 = 3;

pub(super) fn check_python_module_and_classes(
  path: &RepoPath,
  source: &str,
  body: &[Stmt],
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_module_import_band_and_tail_main(path, source, body, diagnostics);
  check_module_public_first_and_stepdown(path, source, body, diagnostics);
  for statement in body {
    if let Stmt::ClassDef(class_definition) = statement {
      check_class_outline(path, source, class_definition, diagnostics);
    }
  }
}

fn check_module_import_band_and_tail_main(
  path: &RepoPath,
  source: &str,
  body: &[Stmt],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut seen_non_import = false;
  for (index, statement) in body.iter().enumerate() {
    if index == 0 && is_docstring_statement(statement) {
      continue;
    }
    if is_import_band_statement(statement) {
      if seen_non_import {
        let (line, span) = line_and_span(source, statement.range());
        diagnostics.push(
          Diagnostic::error(
            path,
            line,
            "py-import-band",
            "Top-level imports must remain in the top module import band.",
          )
          .with_span(span),
        );
      }
    } else {
      seen_non_import = true;
    }

    if let Some(guard_span) = main_guard_header_span(source, statement)
      && index + 1 != body.len()
    {
      let (line, _) = line_and_span(source, statement.range());
      diagnostics.push(
        Diagnostic::error(
          path,
          line,
          "py-tail-main",
          "`if __name__ == '__main__':` must be the final top-level statement.",
        )
        .with_span(guard_span),
      );
    }
  }
}

struct ModuleDefinitionEntry<'a> {
  name: &'a str,
  is_private: bool,
  line: usize,
  span: ByteSpan,
  function_definition: Option<&'a StmtFunctionDef>,
}

fn check_module_public_first_and_stepdown(
  path: &RepoPath,
  source: &str,
  body: &[Stmt],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut definitions = Vec::new();
  let mut definition_names = BTreeSet::new();
  for statement in body {
    match statement {
      Stmt::FunctionDef(function_definition) => {
        let name = function_definition.name.as_str();
        let (line, span) = line_and_span(source, function_definition.name.range);
        definitions.push(ModuleDefinitionEntry {
          name,
          is_private: name.starts_with('_'),
          line,
          span,
          function_definition: Some(function_definition),
        });
        definition_names.insert(name);
      }
      Stmt::ClassDef(class_definition) if !is_colocated_type_class(class_definition) => {
        let name = class_definition.name.as_str();
        let (line, span) = line_and_span(source, class_definition.name.range);
        definitions.push(ModuleDefinitionEntry {
          name,
          is_private: name.starts_with('_'),
          line,
          span,
          function_definition: None,
        });
        definition_names.insert(name);
      }
      _ => {}
    }
  }

  if definitions.is_empty() {
    return;
  }

  let load_allowed = compute_module_load_exempt_privates(body, &definition_names);
  let mut first_call_time_private: Option<(&str, usize)> = None;
  for entry in &definitions {
    if entry.is_private {
      if !load_allowed.contains(entry.name) && first_call_time_private.is_none() {
        first_call_time_private = Some((entry.name, entry.line));
      }
    } else if let Some((private_name, private_line)) = first_call_time_private {
      diagnostics.push(
        Diagnostic::error(
          path,
          entry.line,
          "py-public-first",
          format!(
            "Public item '{}' appears after call-time private helper '{private_name}' (line {private_line}).",
            entry.name
          ),
        )
        .with_span(entry.span),
      );
    }
  }

  let mut seen_tier_names = BTreeSet::new();
  let mut stepdown_nodes = Vec::new();
  for entry in &definitions {
    if let Some(function_definition) = entry.function_definition {
      let tier = u8::from(entry.is_private);
      if seen_tier_names.insert((tier, entry.name)) {
        stepdown_nodes.push(StepdownNode {
          name: entry.name,
          tier,
          line: entry.line,
          span: Some(entry.span),
          body: function_definition,
        });
      }
    }
  }
  check_tiered_call_dag_stepdown(
    path,
    "py-call-stepdown",
    &stepdown_nodes,
    |function_definition, tier_names| collect_fn_body_calls(function_definition, tier_names, false),
    diagnostics,
  );
}

fn check_class_outline(
  path: &RepoPath,
  source: &str,
  class_definition: &StmtClassDef,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut band_entries = Vec::new();
  let mut seen_tier_names = BTreeSet::new();
  let mut stepdown_nodes = Vec::new();

  for item in &class_definition.body {
    let Stmt::FunctionDef(method) = item else {
      continue;
    };
    let name = method.name.as_str();
    let is_dunder = name.starts_with("__") && name.ends_with("__");
    let is_private = name.starts_with('_') && !is_dunder;
    let rank = classify_class_method_rank(method, is_private);
    let (line, span) = line_and_span(source, method.name.range);
    band_entries.push(BandEntry { name, tier: rank, line, span: Some(span) });
    if seen_tier_names.insert((rank.0, name)) {
      stepdown_nodes.push(StepdownNode {
        name,
        tier: rank.0,
        line,
        span: Some(span),
        body: method,
      });
    }
  }

  let class_name = class_definition.name.as_str();
  check_monotonic_bands(
    &band_entries,
    |entry, previous| {
      let diagnostic = if previous.tier.0 == CLASS_TIER_PRIVATE && entry.tier.0 < CLASS_TIER_PRIVATE
      {
        Diagnostic::error(
          path,
          entry.line,
          "py-public-first",
          format!(
            "Public method '{class_name}.{}' appears after private method '{}' (line {}).",
            entry.name, previous.name, previous.line
          ),
        )
      } else {
        Diagnostic::error(
          path,
          entry.line,
          "py-constructor-first",
          format!(
            "Out-of-order method '{class_name}.{}' after '{}' (line {}); order `__new__`/`__init__` -> public `@classmethod` factories -> public methods -> `_private` methods.",
            entry.name, previous.name, previous.line
          ),
        )
      };
      match entry.span {
        Some(span) => diagnostic.with_span(span),
        None => diagnostic,
      }
    },
    diagnostics,
  );

  check_tiered_call_dag_stepdown(
    path,
    "py-call-stepdown",
    &stepdown_nodes,
    |method, tier_names| collect_fn_body_calls(method, tier_names, true),
    diagnostics,
  );
}

fn classify_class_method_rank(method: &StmtFunctionDef, is_private: bool) -> (u8, u8) {
  if is_private {
    return (CLASS_TIER_PRIVATE, 0);
  }
  let name = method.name.as_str();
  if name == "__new__" {
    return (CLASS_TIER_INIT, 0);
  }
  if name == "__init__" {
    return (CLASS_TIER_INIT, 1);
  }
  if method
    .decorator_list
    .iter()
    .any(|decorator| tail_attribute_name(&decorator.expression) == "classmethod")
  {
    return (CLASS_TIER_CLASSMETHOD, 0);
  }
  (CLASS_TIER_PUBLIC, 0)
}

fn is_import_band_statement(statement: &Stmt) -> bool {
  match statement {
    Stmt::Import(_) | Stmt::ImportFrom(_) => true,
    Stmt::If(if_statement) => {
      matches!(&*if_statement.test, Expr::Name(name) if name.id.as_str() == "TYPE_CHECKING")
    }
    _ => false,
  }
}

fn main_guard_header_span(source: &str, statement: &Stmt) -> Option<ByteSpan> {
  if !is_main_guard(statement) {
    return None;
  }
  let Stmt::If(if_statement) = statement else {
    return None;
  };
  let start = if_statement.range.start().to_usize().min(source.len());
  let end = if_statement.test.range().end().to_usize().min(source.len()).max(start);
  Some(ByteSpan::new(start, end))
}

fn is_colocated_type_class(class_definition: &StmtClassDef) -> bool {
  let has_type_base = class_definition.bases().iter().any(|base| {
    matches!(tail_attribute_name(base), "NamedTuple" | "Namespace" | "Protocol" | "TypedDict")
  });
  let has_dataclass_decorator = class_definition
    .decorator_list
    .iter()
    .any(|decorator| is_dataclass_decorator(&decorator.expression));
  if !(has_type_base || has_dataclass_decorator) {
    return false;
  }
  if class_definition.bases().iter().any(|base| tail_attribute_name(base) == "Protocol") {
    return true;
  }
  !class_definition.body.iter().any(|item| matches!(item, Stmt::FunctionDef(_)))
}

fn is_dataclass_decorator(expression: &Expr) -> bool {
  let target = match expression {
    Expr::Call(call) => &*call.func,
    other => other,
  };
  tail_attribute_name(target) == "dataclass"
}

fn compute_module_load_exempt_privates(
  statements: &[Stmt],
  definition_names: &BTreeSet<&str>,
) -> BTreeSet<String> {
  let Some(last_public_index) =
    statements.iter().enumerate().rev().find_map(|(index, statement)| match statement {
      Stmt::FunctionDef(f) if !f.name.starts_with('_') => Some(index),
      Stmt::ClassDef(c) if !c.name.starts_with('_') => Some(index),
      _ => None,
    })
  else {
    return BTreeSet::new();
  };

  let mut private_fn_map: BTreeMap<&str, &StmtFunctionDef> = BTreeMap::new();
  for statement in statements {
    if let Stmt::FunctionDef(function_definition) = statement
      && function_definition.name.starts_with('_')
    {
      private_fn_map.entry(function_definition.name.as_str()).or_insert(function_definition);
    }
  }

  let mut collector = EagerRefCollector {
    candidates: definition_names,
    refs: BTreeSet::new(),
    calls: BTreeSet::new(),
  };
  for (index, statement) in statements.iter().enumerate() {
    let is_definition = matches!(statement, Stmt::FunctionDef(_) | Stmt::ClassDef(_));
    if (index <= last_public_index || !is_definition) && !is_main_guard(statement) {
      collect_eager_statement_refs(statement, &mut collector);
    }
  }

  let mut exempt: BTreeSet<String> =
    collector.refs.into_iter().filter(|name| name.starts_with('_')).collect();
  let private_fn_names: BTreeSet<&str> = private_fn_map.keys().copied().collect();
  let mut worklist: Vec<String> =
    collector.calls.into_iter().filter(|name| private_fn_map.contains_key(name.as_str())).collect();

  while let Some(current) = worklist.pop() {
    exempt.insert(current.clone());
    if let Some(&function_definition) = private_fn_map.get(current.as_str()) {
      for callee in collect_fn_body_calls(function_definition, &private_fn_names, false) {
        if exempt.insert(callee.clone()) {
          worklist.push(callee);
        }
      }
    }
  }
  exempt
}

fn is_main_guard(statement: &Stmt) -> bool {
  let Stmt::If(if_statement) = statement else {
    return false;
  };
  let Expr::Compare(compare) = &*if_statement.test else {
    return false;
  };
  let Some((left, CmpOp::Eq, right)) = compare.as_single() else {
    return false;
  };
  matches!(left, Expr::Name(name) if name.id.as_str() == "__name__")
    && matches!(right, Expr::StringLiteral(literal) if literal.value.to_str() == "__main__")
}

fn collect_eager_statement_refs<'a>(statement: &'a Stmt, collector: &mut EagerRefCollector<'a>) {
  match statement {
    Stmt::FunctionDef(function_definition) => {
      for decorator in &function_definition.decorator_list {
        collector.visit_expr(&decorator.expression);
      }
      for param in function_definition.parameters.iter_non_variadic_params() {
        if let Some(default_expression) = param.default() {
          collector.visit_expr(default_expression);
        }
      }
    }
    Stmt::ClassDef(class_definition) => {
      for decorator in &class_definition.decorator_list {
        collector.visit_expr(&decorator.expression);
      }
      for base in class_definition.bases() {
        collector.visit_expr(base);
      }
      for kw in class_definition.keywords() {
        collector.visit_expr(&kw.value);
      }
      for item in &class_definition.body {
        match item {
          Stmt::FunctionDef(method) => {
            for decorator in &method.decorator_list {
              collector.visit_expr(&decorator.expression);
            }
            for param in method.parameters.iter_non_variadic_params() {
              if let Some(default_expression) = param.default() {
                collector.visit_expr(default_expression);
              }
            }
          }
          Stmt::ClassDef(_) => {}
          other => collector.visit_stmt(other),
        }
      }
    }
    other => collector.visit_stmt(other),
  }
}

struct EagerRefCollector<'a> {
  candidates: &'a BTreeSet<&'a str>,
  refs: BTreeSet<String>,
  calls: BTreeSet<String>,
}

impl<'a> Visitor<'a> for EagerRefCollector<'_> {
  fn visit_stmt(&mut self, statement: &'a Stmt) {
    if matches!(statement, Stmt::FunctionDef(_)) {
      return;
    }
    walk_stmt(self, statement);
  }

  fn visit_expr(&mut self, expression: &'a Expr) {
    if matches!(expression, Expr::Lambda(_)) {
      return;
    }
    if let Expr::Name(name) = expression
      // cSpell:disable-next-line
      && matches!(name.ctx, ExprContext::Load)
      && self.candidates.contains(name.id.as_str())
    {
      self.refs.insert(name.id.to_string());
    }
    if let Expr::Call(call) = expression
      && let Expr::Name(function_name) = &*call.func
      && self.candidates.contains(function_name.id.as_str())
    {
      self.calls.insert(function_name.id.to_string());
    }
    walk_expr(self, expression);
  }
}

fn collect_fn_body_calls(
  function_definition: &StmtFunctionDef,
  tier_names: &BTreeSet<&str>,
  is_method: bool,
) -> BTreeSet<String> {
  let self_param = if is_method {
    let Some(receiver) = first_receiver_name(function_definition) else {
      return BTreeSet::new();
    };
    Some(receiver)
  } else {
    None
  };
  let mut visitor = BodyCallVisitor { tier_names, self_param, refs: BTreeSet::new() };
  for statement in &function_definition.body {
    visitor.visit_stmt(statement);
  }
  visitor.refs
}

fn first_receiver_name(function_definition: &StmtFunctionDef) -> Option<&str> {
  let first = function_definition
    .parameters
    .posonlyargs
    .first()
    .or_else(|| function_definition.parameters.args.first())?;
  let name = first.name().as_str();
  matches!(name, "self" | "cls").then_some(name)
}

struct BodyCallVisitor<'a> {
  tier_names: &'a BTreeSet<&'a str>,
  self_param: Option<&'a str>,
  refs: BTreeSet<String>,
}

impl<'a> Visitor<'a> for BodyCallVisitor<'_> {
  fn visit_stmt(&mut self, statement: &'a Stmt) {
    if matches!(statement, Stmt::ClassDef(_)) {
      return;
    }
    walk_stmt(self, statement);
  }

  fn visit_expr(&mut self, expression: &'a Expr) {
    if let Some(receiver) = self.self_param {
      if let Expr::Attribute(attribute) = expression
        // cSpell:disable-next-line
        && matches!(attribute.ctx, ExprContext::Load)
        && matches!(&*attribute.value, Expr::Name(name) if name.id.as_str() == receiver)
        && self.tier_names.contains(attribute.attr.as_str())
      {
        self.refs.insert(attribute.attr.to_string());
      }
    } else if let Expr::Name(name) = expression
      // cSpell:disable-next-line
      && matches!(name.ctx, ExprContext::Load)
      && self.tier_names.contains(name.id.as_str())
    {
      self.refs.insert(name.id.to_string());
    }
    walk_expr(self, expression);
  }
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
