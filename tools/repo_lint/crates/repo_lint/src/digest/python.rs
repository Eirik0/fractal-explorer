//! Python 3.15 AST public-signature, import, governance, and scalar-constant digest extractors.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_python_ast::visitor::{Visitor, walk_stmt};
use ruff_python_ast::{
  Expr,
  ModModule,
  Number,
  Parameter,
  ParameterWithDefault,
  Parameters,
  PySourceType,
  PythonVersion,
  Stmt,
  StmtFunctionDef,
  UnaryOp,
};
use ruff_python_parser::{ParseOptions, Parsed};
use ruff_text_size::Ranged;

use super::constants::{ExtractedConstant, MAX_CONST_VALUE_LEN, is_upper_const_name};
use super::surface::{elide_sig_middle, truncate_chars};

const MAX_IMPORT_LEN: usize = 100;

#[derive(Default)]
pub(super) struct PythonSurface {
  pub(super) sigs: BTreeSet<String>,
  pub(super) imports: BTreeSet<String>,
  pub(super) gov: BTreeMap<String, i64>,
}

pub(super) fn analyze_python_surface(
  source: &str,
  role: &str,
  allow_report_any: bool,
) -> PythonSurface {
  if source.trim().is_empty() {
    return PythonSurface::default();
  }
  let (boundary_sup, unauth_sup) =
    repo_lint_core::lang::count_python_suppressions(source, allow_report_any);
  let mut gov = BTreeMap::new();
  if role == "prod" {
    gov.insert("python_boundary_decoders".to_owned(), i64::try_from(boundary_sup).unwrap_or(0));
  }
  gov.insert("python_suppressions".to_owned(), i64::try_from(unauth_sup).unwrap_or(0));

  let Some(parsed) = parse_valid_python_315(source) else {
    return PythonSurface { sigs: BTreeSet::new(), imports: BTreeSet::new(), gov };
  };

  let mut import_collector = ImportCollector::default();
  for stmt in &parsed.syntax().body {
    import_collector.visit_stmt(stmt);
  }

  let mut sigs = BTreeSet::new();
  if role == "prod" {
    collect_python_signatures(source, parsed.tokens(), &parsed.syntax().body, &mut sigs);
  }

  PythonSurface { sigs, imports: import_collector.imports, gov }
}

pub(super) fn extract_python_constants(rel: &str, source: &str) -> Vec<ExtractedConstant> {
  let Some(parsed) = parse_valid_python_315(source) else {
    return Vec::new();
  };
  let mut out = Vec::new();
  for stmt in &parsed.syntax().body {
    if let Some((name, value_expr)) = unpack_python_constant(stmt)
      && is_upper_const_name(name)
      && let Some(rendered_val) = render_python_scalar_expr(source, value_expr)
      && rendered_val.chars().count() <= MAX_CONST_VALUE_LEN
    {
      out.push(ExtractedConstant {
        path: rel.to_owned(),
        name: name.to_owned(),
        rendered: format!("{rel}: {name} = {rendered_val}"),
      });
    }
  }
  out
}

fn parse_valid_python_315(source: &str) -> Option<Parsed<ModModule>> {
  if source.contains('\0') {
    return None;
  }
  let opts = ParseOptions::from(PySourceType::Python).with_target_version(PythonVersion::PY315);
  let parsed = ruff_python_parser::parse_unchecked(source, opts)
    .try_into_module()
    .expect("PySourceType::Python always parses into ModModule");
  (parsed.errors().is_empty() && parsed.unsupported_syntax_errors().is_empty()).then_some(parsed)
}

#[derive(Default)]
struct ImportCollector {
  imports: BTreeSet<String>,
}

impl<'a> Visitor<'a> for ImportCollector {
  fn visit_stmt(&mut self, stmt: &'a Stmt) {
    match stmt {
      Stmt::Import(imp) => {
        for alias in &imp.names {
          self.imports.insert(truncate_chars(&format!("import {}", alias.name), MAX_IMPORT_LEN));
        }
      }
      Stmt::ImportFrom(imp_from) => {
        let dots = ".".repeat(usize::try_from(imp_from.level).unwrap_or(0));
        let module = imp_from.module.as_deref().unwrap_or_default();
        let names = imp_from.names.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
        self
          .imports
          .insert(truncate_chars(&format!("from {dots}{module} import {names}"), MAX_IMPORT_LEN));
      }
      _ => {}
    }
    walk_stmt(self, stmt);
  }
}

fn collect_python_signatures(
  source: &str,
  tokens: &Tokens,
  body: &[Stmt],
  out: &mut BTreeSet<String>,
) {
  for stmt in body {
    match stmt {
      Stmt::FunctionDef(fn_def) if !fn_def.name.starts_with('_') => {
        out.insert(format_py_fn_sig(source, tokens, fn_def, ""));
      }
      Stmt::ClassDef(cls_def) if !cls_def.name.starts_with('_') => {
        let bases = cls_def.arguments.as_ref().map_or(&[][..], |args| &args.args);
        let bases_suffix = if bases.is_empty() {
          String::new()
        } else {
          let rendered = bases
            .iter()
            .map(|base| render_clean_expr(source, tokens, base))
            .collect::<Vec<_>>()
            .join(", ");
          format!("({rendered})")
        };
        out.insert(elide_sig_middle(&format!("class {}{bases_suffix}", cls_def.name)));
        let owner = format!("{}.", cls_def.name);
        for child in &cls_def.body {
          if let Stmt::FunctionDef(method) = child
            && !method.name.starts_with('_')
          {
            out.insert(format_py_fn_sig(source, tokens, method, &owner));
          }
        }
      }
      _ => {}
    }
  }
}

fn format_py_fn_sig(
  source: &str,
  tokens: &Tokens,
  fn_def: &StmtFunctionDef,
  owner: &str,
) -> String {
  let prefix = if fn_def.is_async { "async def" } else { "def" };
  let params = format_py_parameters(source, tokens, &fn_def.parameters);
  let ret = fn_def.returns.as_ref().map_or_else(String::new, |ret_expr| {
    format!(" -> {}", render_clean_expr(source, tokens, ret_expr))
  });
  elide_sig_middle(&format!("{prefix} {owner}{}({params}){ret}", fn_def.name))
}

fn format_py_parameters(source: &str, tokens: &Tokens, params: &Parameters) -> String {
  let mut parts = Vec::new();
  if !params.posonlyargs.is_empty() {
    for arg in &params.posonlyargs {
      parts.push(format_py_param_with_default(source, tokens, arg));
    }
    parts.push("/".to_owned());
  }
  for arg in &params.args {
    parts.push(format_py_param_with_default(source, tokens, arg));
  }
  if let Some(vararg) = &params.vararg {
    parts.push(format!("*{}", format_py_param(source, tokens, vararg)));
  } else if !params.kwonlyargs.is_empty() {
    parts.push("*".to_owned());
  }
  for arg in &params.kwonlyargs {
    parts.push(format_py_param_with_default(source, tokens, arg));
  }
  if let Some(kwarg) = &params.kwarg {
    parts.push(format!("**{}", format_py_param(source, tokens, kwarg)));
  }
  parts.join(", ")
}

fn format_py_param_with_default(
  source: &str,
  tokens: &Tokens,
  pwd: &ParameterWithDefault,
) -> String {
  let head = format_py_param(source, tokens, &pwd.parameter);
  let Some(default_expr) = &pwd.default else {
    return head;
  };
  let rendered_default = render_clean_expr(source, tokens, default_expr);
  if pwd.parameter.annotation.is_some() {
    format!("{head} = {rendered_default}")
  } else {
    format!("{head}={rendered_default}")
  }
}

fn format_py_param(source: &str, tokens: &Tokens, param: &Parameter) -> String {
  param.annotation.as_ref().map_or_else(
    || param.name.to_string(),
    |ann| format!("{}: {}", param.name, render_clean_expr(source, tokens, ann)),
  )
}

fn render_clean_expr(source: &str, tokens: &Tokens, expr: &Expr) -> String {
  let range = expr.range();
  let end = range.end().to_usize().min(source.len());
  let mut cursor = range.start().to_usize().min(end);
  let mut buf = String::with_capacity(end - cursor);

  for tok in tokens {
    if tok.kind() != TokenKind::Comment {
      continue;
    }
    let c_start = tok.start().to_usize().min(source.len());
    let c_end = tok.end().to_usize().min(source.len());
    if c_end <= cursor {
      continue;
    }
    if c_start >= end {
      break;
    }
    if c_start > cursor {
      buf.push_str(&source[cursor..c_start]);
    }
    cursor = c_end.min(end);
  }
  if cursor < end {
    buf.push_str(&source[cursor..end]);
  }
  collapse_py_ws(&buf)
}

fn collapse_py_ws(raw: &str) -> String {
  raw
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
    .replace("( ", "(")
    .replace(" )", ")")
    .replace("[ ", "[")
    .replace(" ]", "]")
    .replace(" ,", ",")
    .replace(",]", "]")
}

fn unpack_python_constant(stmt: &Stmt) -> Option<(&str, &Expr)> {
  match stmt {
    Stmt::Assign(assign) if assign.targets.len() == 1 => {
      let Expr::Name(target) = &assign.targets[0] else {
        return None;
      };
      Some((target.id.as_str(), &assign.value))
    }
    Stmt::AnnAssign(ann) => {
      let (Expr::Name(target), Some(val)) = (&*ann.target, ann.value.as_deref()) else {
        return None;
      };
      Some((target.id.as_str(), val))
    }
    _ => None,
  }
}

fn render_python_scalar_expr(source: &str, expr: &Expr) -> Option<String> {
  match expr {
    Expr::NumberLiteral(num) => match &num.value {
      Number::Int(int_val) => Some(int_val.to_string()),
      Number::Float(_) => {
        let range = num.range();
        let end = range.end().to_usize().min(source.len());
        let start = range.start().to_usize().min(end);
        Some(source[start..end].replace('_', ""))
      }
      Number::Complex { .. } => None,
    },
    Expr::StringLiteral(str_lit) => Some(format_python_string_repr(str_lit.value.to_str())),
    Expr::UnaryOp(unary) if unary.op == UnaryOp::USub => {
      let Expr::NumberLiteral(num) = &*unary.operand else {
        return None;
      };
      if !matches!(num.value, Number::Int(_) | Number::Float(_)) {
        return None;
      }
      let inner = render_python_scalar_expr(source, &unary.operand)?;
      Some(format!("-{inner}"))
    }
    _ => None,
  }
}

fn format_python_string_repr(value: &str) -> String {
  let quote = if value.contains('\'') && !value.contains('"') { '"' } else { '\'' };
  let mut out = String::with_capacity(value.len() + 2);
  out.push(quote);
  for ch in value.chars() {
    match ch {
      '\\' => out.push_str("\\\\"),
      c if c == quote => {
        out.push('\\');
        out.push(c);
      }
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      c if (c as u32) < 0x20 || c == '\x7f' => {
        write!(out, "\\x{:02x}", c as u32).expect("write to String never fails");
      }
      c => out.push(c),
    }
  }
  out.push(quote);
  out
}

#[cfg(test)]
#[path = "python_test.rs"]
mod tests;
