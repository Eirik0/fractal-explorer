//! Python signature/body hygiene (`no-ambiguous-bool-params`, `no-nested-named-fns`), executable
//! module predicate (`colocated-test`), and Hypothesis Tier-1 property-test bounds
//! (`prop-case-bound`, `test-prop-tail-band`).

use ruff_python_ast::visitor::{Visitor, walk_stmt};
use ruff_python_ast::{Decorator, Expr, Number, Parameters, Stmt, StmtClassDef};

use super::syntax::{is_docstring_stmt, line_and_span, parse_python_315, tail_attr_name};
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
  for stmt in &parsed.syntax().body {
    match stmt {
      Stmt::FunctionDef(fn_def) if !is_stub_body(&fn_def.body) => return true,
      Stmt::ClassDef(cls_def)
        if !is_protocol_class(cls_def)
          && cls_def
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
  rel: &RepoPath,
  source: &str,
  body: &[Stmt],
  diags: &mut Vec<Diagnostic>,
) {
  let mut guard_diags = Vec::new();
  for stmt in body {
    match stmt {
      Stmt::FunctionDef(fn_def) if !fn_def.name.starts_with('_') => {
        let bool_count = count_positional_bool_params(&fn_def.parameters, false);
        if bool_count >= AMBIGUOUS_BOOL_PARAM_MIN {
          let (line, span) = line_and_span(source, fn_def.name.range);
          guard_diags.push(
            Diagnostic::error(
              rel,
              line,
              RULE_NO_AMBIGUOUS_BOOL_PARAMS,
              format!(
                "Public function '{}' has {bool_count} positional `bool` parameters; use keyword-only `*` flags or an enum/dataclass.",
                fn_def.name
              ),
            )
            .with_span(span),
          );
        }
      }
      Stmt::ClassDef(cls_def) if !cls_def.name.starts_with('_') => {
        for item in &cls_def.body {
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
            guard_diags.push(
              Diagnostic::error(
                rel,
                line,
                RULE_NO_AMBIGUOUS_BOOL_PARAMS,
                format!(
                  "Public method '{}.{}' has {bool_count} positional `bool` parameters; use keyword-only `*` flags or an enum/dataclass.",
                  cls_def.name, method.name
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

  let mut visitor = NestedDefVisitor { rel, source, fn_depth: 0, diags: &mut guard_diags };
  for stmt in body {
    visitor.visit_stmt(stmt);
  }
  guard_diags.sort();
  diags.extend(guard_diags);
}

pub(super) fn check_python_test_properties(
  rel: &RepoPath,
  source: &str,
  body: &[Stmt],
  diags: &mut Vec<Diagnostic>,
) {
  let mut prop_diags = Vec::new();
  let mut first_prop: Option<(&str, usize)> = None;
  check_test_stmt_sequence(rel, source, body, &mut first_prop, &mut prop_diags);
  prop_diags.sort();
  diags.extend(prop_diags);
}

fn check_test_stmt_sequence<'a>(
  rel: &RepoPath,
  source: &str,
  stmts: &'a [Stmt],
  first_prop: &mut Option<(&'a str, usize)>,
  diags: &mut Vec<Diagnostic>,
) {
  for stmt in stmts {
    match stmt {
      Stmt::ClassDef(cls_def) => {
        check_test_stmt_sequence(rel, source, &cls_def.body, first_prop, diags);
      }
      Stmt::FunctionDef(fn_def) => {
        let name = fn_def.name.as_str();
        let (line, span) = line_and_span(source, fn_def.name.range);
        if has_hypothesis_given_decorator(&fn_def.decorator_list) {
          if first_prop.is_none() {
            *first_prop = Some((name, line));
          }
          let max_examples = extract_hypothesis_max_examples(&fn_def.decorator_list);
          if !max_examples.is_some_and(|n| (1..=MAX_TIER1_HYPOTHESIS_EXAMPLES).contains(&n)) {
            diags.push(
              Diagnostic::error(
                rel,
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
          diags.push(
            Diagnostic::error(
              rel,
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
  for (idx, param) in params.posonlyargs.iter().chain(&params.args).enumerate() {
    if is_method
      && idx == 0
      && matches!(param.name().as_str(), "self" | "cls")
      && param.annotation().is_none()
    {
      continue;
    }
    let has_bool_ann = param.annotation().is_some_and(is_bool_annotation);
    let has_bool_default =
      param.default().is_some_and(|expr| matches!(expr, Expr::BooleanLiteral(_)));
    if has_bool_ann || has_bool_default {
      count += 1;
    }
  }
  count
}

fn is_bool_annotation(expr: &Expr) -> bool {
  match expr {
    Expr::Name(name) => name.id.as_str() == "bool",
    Expr::StringLiteral(lit) => lit.value.to_str() == "bool",
    _ => false,
  }
}

struct NestedDefVisitor<'a> {
  rel: &'a RepoPath,
  source: &'a str,
  fn_depth: usize,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visitor<'a> for NestedDefVisitor<'_> {
  fn visit_stmt(&mut self, stmt: &'a Stmt) {
    if let Stmt::FunctionDef(fn_def) = stmt {
      if self.fn_depth > 0 {
        let (line, span) = line_and_span(self.source, fn_def.name.range);
        self.diags.push(
          Diagnostic::error(
            self.rel,
            line,
            RULE_NO_NESTED_NAMED_FNS,
            format!(
              "Nested named `def {}` inside a function or method body is forbidden; lift to a module/class `_helper` or use a lambda.",
              fn_def.name
            ),
          )
          .with_span(span),
        );
      }
      self.fn_depth += 1;
      for inner in &fn_def.body {
        self.visit_stmt(inner);
      }
      self.fn_depth -= 1;
      return;
    }
    walk_stmt(self, stmt);
  }
}

fn is_protocol_class(cls_def: &StmtClassDef) -> bool {
  cls_def.bases().iter().any(|base| tail_attr_name(base) == "Protocol")
}

fn is_stub_body(body: &[Stmt]) -> bool {
  let rem = if body.first().is_some_and(is_docstring_stmt) { &body[1..] } else { body };
  rem.len() == 1
    && matches!(&rem[0], Stmt::Expr(expr_stmt) if matches!(&*expr_stmt.value, Expr::EllipsisLiteral(_)))
}

fn has_hypothesis_given_decorator(decorators: &[Decorator]) -> bool {
  decorators.iter().any(|dec| {
    let target = match &dec.expression {
      Expr::Call(call) => &*call.func,
      other => other,
    };
    tail_attr_name(target) == "given"
  })
}

fn extract_hypothesis_max_examples(decorators: &[Decorator]) -> Option<u64> {
  for dec in decorators {
    let Expr::Call(call) = &dec.expression else {
      continue;
    };
    if tail_attr_name(&call.func) != "settings" {
      continue;
    }
    for kw in &call.arguments.keywords {
      if kw.arg.as_ref().is_some_and(|id| id.as_str() == "max_examples")
        && let Expr::NumberLiteral(num) = &kw.value
        && let Number::Int(int_val) = &num.value
      {
        return Some(int_val.as_u64().unwrap_or(u64::MAX));
      }
    }
  }
  None
}

#[cfg(test)]
#[path = "guards_test.rs"]
mod tests;
