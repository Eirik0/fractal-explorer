//! Python signature/body hygiene (`no-ambiguous-bool-params`, `no-nested-named-fns`), executable
//! module predicate (`colocated-test`), and Hypothesis Tier-1 property-test bounds
//! (`prop-case-bound`, `test-prop-tail-band`).

use ruff_python_ast::visitor::{Visitor, walk_stmt};
use ruff_python_ast::{Decorator, Expr, Number, Parameters, Stmt, StmtClassDef};

use super::syntax::{is_docstring_statement, line_and_span, parse_python_315, tail_attribute_name};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::{
  RULE_NO_AMBIGUOUS_BOOL_PARAMS,
  RULE_NO_NESTED_NAMED_FNS,
  RULE_PROP_CASE_BOUND,
  RULE_TEST_PROP_TAIL_BAND,
};

const AMBIGUOUS_BOOL_PARAM_MIN: usize = 2;
const MAX_TIER1_HYPOTHESIS_EXAMPLES: u64 = 60;

/// Return whether `source` declares at least one non-stub function or non-`Protocol` method body.
#[must_use]
pub(crate) fn python_file_has_executable_code(source: &str) -> bool {
  if source.contains('\0') {
    return false;
  }
  let parsed = parse_python_315(source);
  if !parsed.has_no_syntax_errors() {
    return false;
  }
  for statement in &parsed.syntax().body {
    match statement {
      Stmt::FunctionDef(function_definition) if !is_stub_body(&function_definition.body) => {
        return true;
      }
      Stmt::ClassDef(class_definition)
        if !is_protocol_class(class_definition)
          && class_definition
            .body
            .iter()
            .any(|child| matches!(child, Stmt::FunctionDef(m) if !is_stub_body(&m.body))) =>
      {
        return true;
      }
      _ => {}
    }
  }
  false
}

pub(super) fn check_python_signatures_and_bodies(
  path: &RepoPath,
  source: &str,
  body: &[Stmt],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut guard_diagnostics = Vec::new();
  for statement in body {
    match statement {
      Stmt::FunctionDef(function_definition) if !function_definition.name.starts_with('_') => {
        let bool_count = count_positional_bool_params(&function_definition.parameters, false);
        if bool_count >= AMBIGUOUS_BOOL_PARAM_MIN {
          let (line, span) = line_and_span(source, function_definition.name.range);
          guard_diagnostics.push(
            Diagnostic::error(
              path,
              line,
              RULE_NO_AMBIGUOUS_BOOL_PARAMS,
              format!(
                "Public function '{}' has {bool_count} positional `bool` parameters; use keyword-only `*` flags or an enum/dataclass.",
                function_definition.name
              ),
            )
            .with_span(span),
          );
        }
      }
      Stmt::ClassDef(class_definition) if !class_definition.name.starts_with('_') => {
        for item in &class_definition.body {
          let Stmt::FunctionDef(method) = item else {
            continue;
          };
          let name = method.name.as_str();
          let is_dunder = name.starts_with("__") && name.ends_with("__");
          if name.starts_with('_') && !is_dunder {
            continue;
          }
          let bool_count = count_positional_bool_params(&method.parameters, true);
          if bool_count >= AMBIGUOUS_BOOL_PARAM_MIN {
            let (line, span) = line_and_span(source, method.name.range);
            guard_diagnostics.push(
              Diagnostic::error(
                path,
                line,
                RULE_NO_AMBIGUOUS_BOOL_PARAMS,
                format!(
                  "Public method '{}.{}' has {bool_count} positional `bool` parameters; use keyword-only `*` flags or an enum/dataclass.",
                  class_definition.name, method.name
                ),
              )
              .with_span(span),
            );
          }
        }
      }
      _ => {}
    }
  }

  let mut visitor =
    NestedDefinitionVisitor { path, source, fn_depth: 0, diagnostics: &mut guard_diagnostics };
  for statement in body {
    visitor.visit_stmt(statement);
  }
  guard_diagnostics.sort();
  diagnostics.extend(guard_diagnostics);
}

pub(super) fn check_python_test_properties(
  path: &RepoPath,
  source: &str,
  body: &[Stmt],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut prop_diagnostics = Vec::new();
  let mut first_prop: Option<(&str, usize)> = None;
  check_test_statement_sequence(path, source, body, &mut first_prop, &mut prop_diagnostics);
  prop_diagnostics.sort();
  diagnostics.extend(prop_diagnostics);
}

fn check_test_statement_sequence<'a>(
  path: &RepoPath,
  source: &str,
  statements: &'a [Stmt],
  first_prop: &mut Option<(&'a str, usize)>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for statement in statements {
    match statement {
      Stmt::ClassDef(class_definition) => {
        check_test_statement_sequence(
          path,
          source,
          &class_definition.body,
          first_prop,
          diagnostics,
        );
      }
      Stmt::FunctionDef(function_definition) => {
        let name = function_definition.name.as_str();
        let (line, span) = line_and_span(source, function_definition.name.range);
        if has_hypothesis_given_decorator(&function_definition.decorator_list) {
          if first_prop.is_none() {
            *first_prop = Some((name, line));
          }
          let max_examples = extract_hypothesis_max_examples(&function_definition.decorator_list);
          if !max_examples.is_some_and(|n| (1..=MAX_TIER1_HYPOTHESIS_EXAMPLES).contains(&n)) {
            diagnostics.push(
              Diagnostic::error(
                path,
                line,
                RULE_PROP_CASE_BOUND,
                format!(
                  "Hypothesis property test '{name}' must declare `@settings(max_examples=1..{MAX_TIER1_HYPOTHESIS_EXAMPLES})`."
                ),
              )
              .with_span(span),
            );
          }
        } else if name.starts_with("test_")
          && let Some((prop_name, prop_line)) = *first_prop
        {
          diagnostics.push(
            Diagnostic::error(
              path,
              line,
              RULE_TEST_PROP_TAIL_BAND,
              format!(
                "Deterministic test '{name}' appears after Hypothesis `@given` test '{prop_name}' (line {prop_line}); keep property tests in a contiguous tail band."
              ),
            )
            .with_span(span),
          );
        }
      }
      _ => {}
    }
  }
}

fn count_positional_bool_params(params: &Parameters, is_method: bool) -> usize {
  let mut count = 0usize;
  for (i, param) in params.posonlyargs.iter().chain(&params.args).enumerate() {
    if is_method
      && i == 0
      && matches!(param.name().as_str(), "self" | "cls")
      && param.annotation().is_none()
    {
      continue;
    }
    let has_bool_annotation = param.annotation().is_some_and(is_bool_annotation);
    let has_bool_default =
      param.default().is_some_and(|expression| matches!(expression, Expr::BooleanLiteral(_)));
    if has_bool_annotation || has_bool_default {
      count += 1;
    }
  }
  count
}

fn is_bool_annotation(expression: &Expr) -> bool {
  match expression {
    Expr::Name(name) => name.id.as_str() == "bool",
    Expr::StringLiteral(literal) => literal.value.to_str() == "bool",
    _ => false,
  }
}

struct NestedDefinitionVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  fn_depth: usize,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visitor<'a> for NestedDefinitionVisitor<'_> {
  fn visit_stmt(&mut self, statement: &'a Stmt) {
    if let Stmt::FunctionDef(function_definition) = statement {
      if self.fn_depth > 0 {
        let (line, span) = line_and_span(self.source, function_definition.name.range);
        self.diagnostics.push(
          Diagnostic::error(
            self.path,
            line,
            RULE_NO_NESTED_NAMED_FNS,
            format!(
              "Nested named `def {}` inside a function or method body is forbidden; lift to a module/class `_helper` or use a lambda.",
              function_definition.name
            ),
          )
          .with_span(span),
        );
      }
      self.fn_depth += 1;
      for inner in &function_definition.body {
        self.visit_stmt(inner);
      }
      self.fn_depth -= 1;
      return;
    }
    walk_stmt(self, statement);
  }
}

fn is_protocol_class(class_definition: &StmtClassDef) -> bool {
  class_definition.bases().iter().any(|base| tail_attribute_name(base) == "Protocol")
}

fn is_stub_body(body: &[Stmt]) -> bool {
  let remaining = if body.first().is_some_and(is_docstring_statement) { &body[1..] } else { body };
  remaining.len() == 1
    && matches!(
      &remaining[0],
      Stmt::Expr(inner) if matches!(&*inner.value, Expr::EllipsisLiteral(_))
    )
}

fn has_hypothesis_given_decorator(decorators: &[Decorator]) -> bool {
  decorators.iter().any(|decorator| {
    let target = match &decorator.expression {
      Expr::Call(call) => &*call.func,
      other => other,
    };
    tail_attribute_name(target) == "given"
  })
}

fn extract_hypothesis_max_examples(decorators: &[Decorator]) -> Option<u64> {
  for decorator in decorators {
    let Expr::Call(call) = &decorator.expression else {
      continue;
    };
    if tail_attribute_name(&call.func) != "settings" {
      continue;
    }
    for kw in &call.arguments.keywords {
      if kw.arg.as_ref().is_some_and(|id| id.as_str() == "max_examples")
        && let Expr::NumberLiteral(number) = &kw.value
        && let Number::Int(int_value) = &number.value
      {
        return Some(int_value.as_u64().unwrap_or(u64::MAX));
      }
    }
  }
  None
}

#[cfg(test)]
#[path = "guards_test.rs"]
mod tests;
