//! Rust and TypeScript scalar constant extractors for peer-boundary digest parity.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
  Declaration,
  Expression,
  ModuleDeclaration,
  UnaryOperator,
  VariableDeclarationKind,
};
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};
use serde::Serialize;
use syn::{Expr, Item, Lit, UnOp};

use super::surface::slice_span;

pub(super) const MAX_CONST_VALUE_LEN: usize = 72;
const MIN_CONST_NAME_LEN: usize = 3;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(super) struct ExtractedConstant {
  pub(super) path: String,
  pub(super) name: String,
  pub(super) rendered: String,
}

pub(super) fn extract_rust_constants(rel: &str, source: &str) -> Vec<ExtractedConstant> {
  let Ok(parsed) = syn::parse_file(source) else {
    return Vec::new();
  };
  let mut out = Vec::new();
  for item in parsed.items {
    if let Item::Const(c) = item {
      let name = c.ident.to_string();
      if is_upper_const_name(&name)
        && let Some(val) = render_rust_scalar_expr(&c.expr)
        && val.len() <= MAX_CONST_VALUE_LEN
      {
        out.push(ExtractedConstant {
          path: rel.to_owned(),
          rendered: format!("{rel}: {name} = {val}"),
          name,
        });
      }
    }
  }
  out
}

pub(super) fn extract_ts_constants(rel: &str, source: &str) -> Vec<ExtractedConstant> {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return Vec::new();
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let mut out = Vec::new();

  for stmt in &parsed.program.body {
    let opt_var = if let Some(ModuleDeclaration::ExportDeclaration(exp)) =
      stmt.as_module_declaration()
      && let Declaration::VariableDeclaration(v) = &exp.declaration
    {
      Some(v)
    } else if let Some(Declaration::VariableDeclaration(v)) = stmt.as_declaration() {
      Some(v)
    } else {
      None
    };
    if let Some(var_decl) = opt_var
      && var_decl.kind == VariableDeclarationKind::Const
    {
      for declarator in &var_decl.declarations {
        if let Some(id) = declarator.id.get_binding_identifier()
          && is_upper_const_name(id.name.as_str())
          && let Some(init) = &declarator.init
          && let Some(val) = render_ts_scalar_expr(source, init)
          && val.len() <= MAX_CONST_VALUE_LEN
        {
          let name = id.name.to_string();
          out.push(ExtractedConstant {
            path: rel.to_owned(),
            rendered: format!("{rel}: {name} = {val}"),
            name,
          });
        }
      }
    }
  }
  out
}

pub(super) fn is_upper_const_name(name: &str) -> bool {
  name.len() >= MIN_CONST_NAME_LEN
    && name.chars().next().is_some_and(|ch| ch.is_ascii_uppercase())
    && name.chars().all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

fn render_rust_scalar_expr(expr: &Expr) -> Option<String> {
  match expr {
    Expr::Lit(el) => match &el.lit {
      Lit::Int(i) => Some(i.token().to_string()),
      Lit::Float(f) => Some(f.token().to_string()),
      Lit::Str(s) => Some(s.token().to_string()),
      _ => None,
    },
    Expr::Unary(u) if matches!(u.op, UnOp::Neg(_)) => {
      let inner = render_rust_scalar_expr(&u.expr)?;
      (!inner.starts_with('"')).then(|| format!("-{inner}"))
    }
    _ => None,
  }
}

fn render_ts_scalar_expr(source: &str, expr: &Expression<'_>) -> Option<String> {
  match expr {
    Expression::NumericLiteral(_) | Expression::StringLiteral(_) => {
      Some(slice_span(source, expr.span().start, expr.span().end).to_owned())
    }
    Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
      if matches!(u.argument, Expression::NumericLiteral(_)) {
        Some(slice_span(source, u.span.start, u.span.end).to_owned())
      } else {
        None
      }
    }
    _ => None,
  }
}
