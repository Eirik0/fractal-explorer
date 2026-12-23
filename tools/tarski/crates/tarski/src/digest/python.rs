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
use super::surface::{elide_signature_middle, truncate_chars};

const MAX_IMPORT_LEN: usize = 100;

#[derive(Default)]
pub(super) struct PythonSurface {
  pub(super) signatures: BTreeSet<String>,
  pub(super) imports: BTreeSet<String>,
  pub(super) governance: BTreeMap<String, i64>,
}

pub(super) fn analyze_python_surface(
  source: &str,
  role: &str,
  allow_report_any: bool,
) -> PythonSurface {
  if source.trim().is_empty() {
    return PythonSurface::default();
  }
  let (boundary_suppressions, unauthorized_suppressions) =
    tarski_core::lang::count_python_suppressions(source, allow_report_any);
  let mut governance = BTreeMap::new();
  if role == "prod" {
    governance.insert(
      "python_boundary_decoders".to_owned(),
      i64::try_from(boundary_suppressions).unwrap_or(0),
    );
  }
  governance.insert(
    "python_suppressions".to_owned(),
    i64::try_from(unauthorized_suppressions).unwrap_or(0),
  );

  let Some(parsed) = parse_valid_python_315(source) else {
    return PythonSurface { signatures: BTreeSet::new(), imports: BTreeSet::new(), governance };
  };

  let mut import_collector = ImportCollector::default();
  for statement in &parsed.syntax().body {
    import_collector.visit_stmt(statement);
  }

  let mut signatures = BTreeSet::new();
  if role == "prod" {
    collect_python_signatures(source, parsed.tokens(), &parsed.syntax().body, &mut signatures);
  }

  PythonSurface { signatures, imports: import_collector.imports, governance }
}

pub(super) fn extract_python_constants(path: &str, source: &str) -> Vec<ExtractedConstant> {
  let Some(parsed) = parse_valid_python_315(source) else {
    return Vec::new();
  };
  let mut out = Vec::new();
  for statement in &parsed.syntax().body {
    if let Some((name, value_expression)) = unpack_python_constant(statement)
      && is_upper_const_name(name)
      && let Some(rendered_value) = render_python_scalar_expression(source, value_expression)
      && rendered_value.chars().count() <= MAX_CONST_VALUE_LEN
    {
      out.push(ExtractedConstant {
        path: path.to_owned(),
        name: name.to_owned(),
        rendered: format!("{path}: {name} = {rendered_value}"),
      });
    }
  }
  out
}

fn parse_valid_python_315(source: &str) -> Option<Parsed<ModModule>> {
  if source.contains('\0') {
    return None;
  }
  let options = ParseOptions::from(PySourceType::Python).with_target_version(PythonVersion::PY315);
  let parsed = ruff_python_parser::parse_unchecked(source, options)
    .try_into_module()
    .expect("PySourceType::Python always parses into ModModule");
  (parsed.errors().is_empty() && parsed.unsupported_syntax_errors().is_empty()).then_some(parsed)
}

#[derive(Default)]
struct ImportCollector {
  imports: BTreeSet<String>,
}

impl<'a> Visitor<'a> for ImportCollector {
  fn visit_stmt(&mut self, statement: &'a Stmt) {
    match statement {
      Stmt::Import(import_statement) => {
        for alias in &import_statement.names {
          self.imports.insert(truncate_chars(&format!("import {}", alias.name), MAX_IMPORT_LEN));
        }
      }
      Stmt::ImportFrom(import_from) => {
        let dots = ".".repeat(usize::try_from(import_from.level).unwrap_or(0));
        let module = import_from.module.as_deref().unwrap_or_default();
        let names =
          import_from.names.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
        self
          .imports
          .insert(truncate_chars(&format!("from {dots}{module} import {names}"), MAX_IMPORT_LEN));
      }
      _ => {}
    }
    walk_stmt(self, statement);
  }
}

fn collect_python_signatures(
  source: &str,
  tokens: &Tokens,
  body: &[Stmt],
  out: &mut BTreeSet<String>,
) {
  for statement in body {
    match statement {
      Stmt::FunctionDef(function_definition) if !function_definition.name.starts_with('_') => {
        out.insert(format_py_fn_signature(source, tokens, function_definition, ""));
      }
      Stmt::ClassDef(class_definition) if !class_definition.name.starts_with('_') => {
        let bases = class_definition.arguments.as_ref().map_or(&[][..], |args| &args.args);
        let bases_suffix = if bases.is_empty() {
          String::new()
        } else {
          let rendered = bases
            .iter()
            .map(|base| render_clean_expression(source, tokens, base))
            .collect::<Vec<_>>()
            .join(", ");
          format!("({rendered})")
        };
        out.insert(elide_signature_middle(&format!(
          "class {}{bases_suffix}",
          class_definition.name
        )));
        let owner = format!("{}.", class_definition.name);
        for child in &class_definition.body {
          if let Stmt::FunctionDef(method) = child
            && !method.name.starts_with('_')
          {
            out.insert(format_py_fn_signature(source, tokens, method, &owner));
          }
        }
      }
      _ => {}
    }
  }
}

fn format_py_fn_signature(
  source: &str,
  tokens: &Tokens,
  function_definition: &StmtFunctionDef,
  owner: &str,
) -> String {
  let prefix = if function_definition.is_async { "async def" } else { "def" };
  let params = format_py_parameters(source, tokens, &function_definition.parameters);
  let return_annotation =
    function_definition.returns.as_ref().map_or_else(String::new, |return_expression| {
      format!(" -> {}", render_clean_expression(source, tokens, return_expression))
    });
  elide_signature_middle(&format!(
    "{prefix} {owner}{}({params}){return_annotation}",
    function_definition.name
  ))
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
  let Some(default_expression) = &pwd.default else {
    return head;
  };
  let rendered_default = render_clean_expression(source, tokens, default_expression);
  if pwd.parameter.annotation.is_some() {
    format!("{head} = {rendered_default}")
  } else {
    format!("{head}={rendered_default}")
  }
}

fn format_py_param(source: &str, tokens: &Tokens, param: &Parameter) -> String {
  param.annotation.as_ref().map_or_else(
    || param.name.to_string(),
    |ann| format!("{}: {}", param.name, render_clean_expression(source, tokens, ann)),
  )
}

fn render_clean_expression(source: &str, tokens: &Tokens, expression: &Expr) -> String {
  let range = expression.range();
  let end = range.end().to_usize().min(source.len());
  let mut cursor = range.start().to_usize().min(end);
  let mut buffer = String::with_capacity(end - cursor);

  for token in tokens {
    if token.kind() != TokenKind::Comment {
      continue;
    }
    let c_start = token.start().to_usize().min(source.len());
    let c_end = token.end().to_usize().min(source.len());
    if c_end <= cursor {
      continue;
    }
    if c_start >= end {
      break;
    }
    if c_start > cursor {
      buffer.push_str(&source[cursor..c_start]);
    }
    cursor = c_end.min(end);
  }
  if cursor < end {
    buffer.push_str(&source[cursor..end]);
  }
  collapse_py_whitespace(&buffer)
}

fn collapse_py_whitespace(raw: &str) -> String {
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

fn unpack_python_constant(statement: &Stmt) -> Option<(&str, &Expr)> {
  match statement {
    Stmt::Assign(assign) if assign.targets.len() == 1 => {
      let Expr::Name(target) = &assign.targets[0] else {
        return None;
      };
      Some((target.id.as_str(), &assign.value))
    }
    Stmt::AnnAssign(ann) => {
      let (Expr::Name(target), Some(value)) = (&*ann.target, ann.value.as_deref()) else {
        return None;
      };
      Some((target.id.as_str(), value))
    }
    _ => None,
  }
}

fn render_python_scalar_expression(source: &str, expression: &Expr) -> Option<String> {
  match expression {
    Expr::NumberLiteral(number) => match &number.value {
      Number::Int(int_value) => Some(int_value.to_string()),
      Number::Float(_) => {
        let range = number.range();
        let end = range.end().to_usize().min(source.len());
        let start = range.start().to_usize().min(end);
        Some(source[start..end].replace('_', ""))
      }
      Number::Complex { .. } => None,
    },
    Expr::StringLiteral(string_literal) => {
      Some(format_python_string_repr(string_literal.value.to_str()))
    }
    Expr::UnaryOp(unary) if unary.op == UnaryOp::USub => {
      let Expr::NumberLiteral(number) = &*unary.operand else {
        return None;
      };
      if !matches!(number.value, Number::Int(_) | Number::Float(_)) {
        return None;
      }
      let inner = render_python_scalar_expression(source, &unary.operand)?;
      Some(format!("-{inner}"))
    }
    _ => None,
  }
}

fn format_python_string_repr(value: &str) -> String {
  let quote = if value.contains('\'') && !value.contains('"') { '"' } else { '\'' };
  let mut out = String::with_capacity(value.len() + 2);
  out.push(quote);
  for character in value.chars() {
    match character {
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
