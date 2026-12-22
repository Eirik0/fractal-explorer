//! Python 3.15 module and class outline verifier (`py-import-band`, `py-tail-main`,
//! `py-public-first`, `py-constructor-first`, `py-call-stepdown`).

use std::collections::{BTreeMap, BTreeSet};

use ruff_python_ast::visitor::{Visitor, walk_expr, walk_stmt};
use ruff_python_ast::{CmpOp, Expr, ExprContext, Stmt, StmtClassDef, StmtFunctionDef};
use ruff_text_size::Ranged;

use super::syntax::{is_docstring_stmt, line_and_span, tail_attr_name};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::rules::ordering::{BandEntry, check_monotonic_bands};
use crate::rules::stepdown::{StepdownNode, check_tiered_call_dag_stepdown};

const CLASS_TIER_INIT: u8 = 0;
const CLASS_TIER_CLASSMETHOD: u8 = 1;
const CLASS_TIER_PUBLIC: u8 = 2;
const CLASS_TIER_PRIVATE: u8 = 3;

pub(super) fn check_python_module_and_classes(
  rel: &RepoPath,
  source: &str,
  body: &[Stmt],
  diags: &mut Vec<Diagnostic>,
) {
  check_module_import_band_and_tail_main(rel, source, body, diags);
  check_module_public_first_and_stepdown(rel, source, body, diags);
  for stmt in body {
    if let Stmt::ClassDef(cls_def) = stmt {
      check_class_outline(rel, source, cls_def, diags);
    }
  }
}

fn check_module_import_band_and_tail_main(
  rel: &RepoPath,
  source: &str,
  body: &[Stmt],
  diags: &mut Vec<Diagnostic>,
) {
  let mut seen_non_import = false;
  for (idx, stmt) in body.iter().enumerate() {
    if idx == 0 && is_docstring_stmt(stmt) {
      continue;
    }
    if is_import_band_stmt(stmt) {
      if seen_non_import {
        let (line, span) = line_and_span(source, stmt.range());
        diags.push(
          Diagnostic::error(
            rel,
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

    if let Some(guard_span) = main_guard_header_span(source, stmt)
      && idx + 1 != body.len()
    {
      let (line, _) = line_and_span(source, stmt.range());
      diags.push(
        Diagnostic::error(
          rel,
          line,
          "py-tail-main",
          "`if __name__ == '__main__':` must be the final top-level statement.",
        )
        .with_span(guard_span),
      );
    }
  }
}

struct ModuleDefEntry<'a> {
  name: &'a str,
  is_private: bool,
  line: usize,
  span: ByteSpan,
  fn_def: Option<&'a StmtFunctionDef>,
}

fn check_module_public_first_and_stepdown(
  rel: &RepoPath,
  source: &str,
  body: &[Stmt],
  diags: &mut Vec<Diagnostic>,
) {
  let mut defs = Vec::new();
  let mut def_names = BTreeSet::new();
  for stmt in body {
    match stmt {
      Stmt::FunctionDef(fn_def) => {
        let name = fn_def.name.as_str();
        let (line, span) = line_and_span(source, fn_def.name.range);
        defs.push(ModuleDefEntry {
          name,
          is_private: name.starts_with('_'),
          line,
          span,
          fn_def: Some(fn_def),
        });
        def_names.insert(name);
      }
      Stmt::ClassDef(cls_def) if !is_colocated_type_class(cls_def) => {
        let name = cls_def.name.as_str();
        let (line, span) = line_and_span(source, cls_def.name.range);
        defs.push(ModuleDefEntry {
          name,
          is_private: name.starts_with('_'),
          line,
          span,
          fn_def: None,
        });
        def_names.insert(name);
      }
      _ => {}
    }
  }

  if defs.is_empty() {
    return;
  }

  let load_allowed = compute_module_load_exempt_privates(body, &def_names);
  let mut first_call_time_private: Option<(&str, usize)> = None;
  for entry in &defs {
    if entry.is_private {
      if !load_allowed.contains(entry.name) && first_call_time_private.is_none() {
        first_call_time_private = Some((entry.name, entry.line));
      }
    } else if let Some((priv_name, priv_line)) = first_call_time_private {
      diags.push(
        Diagnostic::error(
          rel,
          entry.line,
          "py-public-first",
          format!(
            "Public item '{}' appears after call-time private helper '{priv_name}' (line {priv_line}).",
            entry.name
          ),
        )
        .with_span(entry.span),
      );
    }
  }

  let mut seen_tier_names = BTreeSet::new();
  let mut stepdown_nodes = Vec::new();
  for entry in &defs {
    if let Some(fn_def) = entry.fn_def {
      let tier = u8::from(entry.is_private);
      if seen_tier_names.insert((tier, entry.name)) {
        stepdown_nodes.push(StepdownNode {
          name: entry.name,
          tier,
          line: entry.line,
          span: Some(entry.span),
          body: fn_def,
        });
      }
    }
  }
  check_tiered_call_dag_stepdown(
    rel,
    "py-call-stepdown",
    &stepdown_nodes,
    |fn_def, tier_names| collect_fn_body_calls(fn_def, tier_names, false),
    diags,
  );
}

fn check_class_outline(
  rel: &RepoPath,
  source: &str,
  cls_def: &StmtClassDef,
  diags: &mut Vec<Diagnostic>,
) {
  let mut band_entries = Vec::new();
  let mut seen_tier_names = BTreeSet::new();
  let mut stepdown_nodes = Vec::new();

  for item in &cls_def.body {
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

  let cls_name = cls_def.name.as_str();
  check_monotonic_bands(
    &band_entries,
    |entry, prev| {
      let diag = if prev.tier.0 == CLASS_TIER_PRIVATE && entry.tier.0 < CLASS_TIER_PRIVATE {
        Diagnostic::error(
          rel,
          entry.line,
          "py-public-first",
          format!(
            "Public method '{cls_name}.{}' appears after private method '{}' (line {}).",
            entry.name, prev.name, prev.line
          ),
        )
      } else {
        Diagnostic::error(
          rel,
          entry.line,
          "py-constructor-first",
          format!(
            "Out-of-order method '{cls_name}.{}' after '{}' (line {}); order `__new__`/`__init__` -> public `@classmethod` factories -> public methods -> `_private` methods.",
            entry.name, prev.name, prev.line
          ),
        )
      };
      match entry.span {
        Some(span) => diag.with_span(span),
        None => diag,
      }
    },
    diags,
  );

  check_tiered_call_dag_stepdown(
    rel,
    "py-call-stepdown",
    &stepdown_nodes,
    |method, tier_names| collect_fn_body_calls(method, tier_names, true),
    diags,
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
  if method.decorator_list.iter().any(|dec| tail_attr_name(&dec.expression) == "classmethod") {
    return (CLASS_TIER_CLASSMETHOD, 0);
  }
  (CLASS_TIER_PUBLIC, 0)
}

fn is_import_band_stmt(stmt: &Stmt) -> bool {
  match stmt {
    Stmt::Import(_) | Stmt::ImportFrom(_) => true,
    Stmt::If(if_stmt) => {
      matches!(&*if_stmt.test, Expr::Name(name) if name.id.as_str() == "TYPE_CHECKING")
    }
    _ => false,
  }
}

fn main_guard_header_span(source: &str, stmt: &Stmt) -> Option<ByteSpan> {
  if !is_main_guard(stmt) {
    return None;
  }
  let Stmt::If(if_stmt) = stmt else {
    return None;
  };
  let start = if_stmt.range.start().to_usize().min(source.len());
  let end = if_stmt.test.range().end().to_usize().min(source.len()).max(start);
  Some(ByteSpan::new(start, end))
}

fn is_colocated_type_class(cls_def: &StmtClassDef) -> bool {
  let has_type_base = cls_def.bases().iter().any(|base| {
    matches!(tail_attr_name(base), "NamedTuple" | "Namespace" | "Protocol" | "TypedDict")
  });
  let has_dataclass_dec =
    cls_def.decorator_list.iter().any(|dec| is_dataclass_decorator(&dec.expression));
  if !(has_type_base || has_dataclass_dec) {
    return false;
  }
  if cls_def.bases().iter().any(|base| tail_attr_name(base) == "Protocol") {
    return true;
  }
  !cls_def.body.iter().any(|item| matches!(item, Stmt::FunctionDef(_)))
}

fn is_dataclass_decorator(expr: &Expr) -> bool {
  let target = match expr {
    Expr::Call(call) => &*call.func,
    other => other,
  };
  tail_attr_name(target) == "dataclass"
}

fn compute_module_load_exempt_privates(
  stmts: &[Stmt],
  def_names: &BTreeSet<&str>,
) -> BTreeSet<String> {
  let Some(last_public_idx) = stmts.iter().enumerate().rev().find_map(|(idx, stmt)| match stmt {
    Stmt::FunctionDef(f) if !f.name.starts_with('_') => Some(idx),
    Stmt::ClassDef(c) if !c.name.starts_with('_') => Some(idx),
    _ => None,
  }) else {
    return BTreeSet::new();
  };

  let mut priv_fn_map: BTreeMap<&str, &StmtFunctionDef> = BTreeMap::new();
  for stmt in stmts {
    if let Stmt::FunctionDef(fn_def) = stmt
      && fn_def.name.starts_with('_')
    {
      priv_fn_map.entry(fn_def.name.as_str()).or_insert(fn_def);
    }
  }

  let mut collector =
    EagerRefCollector { candidates: def_names, refs: BTreeSet::new(), calls: BTreeSet::new() };
  for (idx, stmt) in stmts.iter().enumerate() {
    let is_def = matches!(stmt, Stmt::FunctionDef(_) | Stmt::ClassDef(_));
    if (idx <= last_public_idx || !is_def) && !is_main_guard(stmt) {
      collect_eager_stmt_refs(stmt, &mut collector);
    }
  }

  let mut exempt: BTreeSet<String> =
    collector.refs.into_iter().filter(|name| name.starts_with('_')).collect();
  let priv_fn_names: BTreeSet<&str> = priv_fn_map.keys().copied().collect();
  let mut worklist: Vec<String> =
    collector.calls.into_iter().filter(|name| priv_fn_map.contains_key(name.as_str())).collect();

  while let Some(current) = worklist.pop() {
    exempt.insert(current.clone());
    if let Some(&fn_def) = priv_fn_map.get(current.as_str()) {
      for callee in collect_fn_body_calls(fn_def, &priv_fn_names, false) {
        if exempt.insert(callee.clone()) {
          worklist.push(callee);
        }
      }
    }
  }
  exempt
}

fn is_main_guard(stmt: &Stmt) -> bool {
  let Stmt::If(if_stmt) = stmt else {
    return false;
  };
  let Expr::Compare(cmp) = &*if_stmt.test else {
    return false;
  };
  let Some((left, CmpOp::Eq, right)) = cmp.as_single() else {
    return false;
  };
  matches!(left, Expr::Name(name) if name.id.as_str() == "__name__")
    && matches!(right, Expr::StringLiteral(lit) if lit.value.to_str() == "__main__")
}

fn collect_eager_stmt_refs<'a>(stmt: &'a Stmt, collector: &mut EagerRefCollector<'a>) {
  match stmt {
    Stmt::FunctionDef(fn_def) => {
      for dec in &fn_def.decorator_list {
        collector.visit_expr(&dec.expression);
      }
      for param in fn_def.parameters.iter_non_variadic_params() {
        if let Some(default_expr) = param.default() {
          collector.visit_expr(default_expr);
        }
      }
    }
    Stmt::ClassDef(cls_def) => {
      for dec in &cls_def.decorator_list {
        collector.visit_expr(&dec.expression);
      }
      for base in cls_def.bases() {
        collector.visit_expr(base);
      }
      for kw in cls_def.keywords() {
        collector.visit_expr(&kw.value);
      }
      for item in &cls_def.body {
        match item {
          Stmt::FunctionDef(method) => {
            for dec in &method.decorator_list {
              collector.visit_expr(&dec.expression);
            }
            for param in method.parameters.iter_non_variadic_params() {
              if let Some(default_expr) = param.default() {
                collector.visit_expr(default_expr);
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
  fn visit_stmt(&mut self, stmt: &'a Stmt) {
    if matches!(stmt, Stmt::FunctionDef(_)) {
      return;
    }
    walk_stmt(self, stmt);
  }

  fn visit_expr(&mut self, expr: &'a Expr) {
    if matches!(expr, Expr::Lambda(_)) {
      return;
    }
    if let Expr::Name(name) = expr
      && matches!(name.ctx, ExprContext::Load)
      && self.candidates.contains(name.id.as_str())
    {
      self.refs.insert(name.id.to_string());
    }
    if let Expr::Call(call) = expr
      && let Expr::Name(func_name) = &*call.func
      && self.candidates.contains(func_name.id.as_str())
    {
      self.calls.insert(func_name.id.to_string());
    }
    walk_expr(self, expr);
  }
}

fn collect_fn_body_calls(
  fn_def: &StmtFunctionDef,
  tier_names: &BTreeSet<&str>,
  is_method: bool,
) -> BTreeSet<String> {
  let self_param = if is_method {
    let Some(recv) = first_receiver_name(fn_def) else {
      return BTreeSet::new();
    };
    Some(recv)
  } else {
    None
  };
  let mut visitor = BodyCallVisitor { tier_names, self_param, refs: BTreeSet::new() };
  for stmt in &fn_def.body {
    visitor.visit_stmt(stmt);
  }
  visitor.refs
}

fn first_receiver_name(fn_def: &StmtFunctionDef) -> Option<&str> {
  let first = fn_def.parameters.posonlyargs.first().or_else(|| fn_def.parameters.args.first())?;
  let name = first.name().as_str();
  matches!(name, "self" | "cls").then_some(name)
}

struct BodyCallVisitor<'a> {
  tier_names: &'a BTreeSet<&'a str>,
  self_param: Option<&'a str>,
  refs: BTreeSet<String>,
}

impl<'a> Visitor<'a> for BodyCallVisitor<'_> {
  fn visit_stmt(&mut self, stmt: &'a Stmt) {
    if matches!(stmt, Stmt::ClassDef(_)) {
      return;
    }
    walk_stmt(self, stmt);
  }

  fn visit_expr(&mut self, expr: &'a Expr) {
    if let Some(recv) = self.self_param {
      if let Expr::Attribute(attr) = expr
        && matches!(attr.ctx, ExprContext::Load)
        && matches!(&*attr.value, Expr::Name(name) if name.id.as_str() == recv)
        && self.tier_names.contains(attr.attr.as_str())
      {
        self.refs.insert(attr.attr.to_string());
      }
    } else if let Expr::Name(name) = expr
      && matches!(name.ctx, ExprContext::Load)
      && self.tier_names.contains(name.id.as_str())
    {
      self.refs.insert(name.id.to_string());
    }
    walk_expr(self, expr);
  }
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
