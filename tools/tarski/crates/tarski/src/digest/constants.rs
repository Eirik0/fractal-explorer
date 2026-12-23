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

pub(super) fn extract_rust_constants(path: &str, source: &str) -> Vec<ExtractedConstant> {
  let Ok(parsed) = syn::parse_file(source) else {
    return Vec::new();
  };
  let mut out = Vec::new();
  for item in parsed.items {
    if let Item::Const(c) = item {
      let name = c.ident.to_string();
      if is_upper_const_name(&name)
        && let Some(value) = render_rust_scalar_expression(&c.expr)
        && value.len() <= MAX_CONST_VALUE_LEN
      {
        out.push(ExtractedConstant {
          path: path.to_owned(),
          rendered: format!("{path}: {name} = {value}"),
          name,
        });
      }
    }
  }
  out
}

pub(super) fn extract_ts_constants(path: &str, source: &str) -> Vec<ExtractedConstant> {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path) else {
    return Vec::new();
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let mut out = Vec::new();

  for statement in &parsed.program.body {
    let maybe_declaration = if let Some(ModuleDeclaration::ExportDeclaration(exp)) =
      statement.as_module_declaration()
      && let Declaration::VariableDeclaration(v) = &exp.declaration
    {
      Some(v)
    } else if let Some(Declaration::VariableDeclaration(v)) = statement.as_declaration() {
      Some(v)
    } else {
      None
    };
    if let Some(declaration) = maybe_declaration
      && declaration.kind == VariableDeclarationKind::Const
    {
      for declarator in &declaration.declarations {
        if let Some(id) = declarator.id.get_binding_identifier()
          && is_upper_const_name(id.name.as_str())
          && let Some(init) = &declarator.init
          && let Some(value) = render_ts_scalar_expression(source, init)
          && value.len() <= MAX_CONST_VALUE_LEN
        {
          let name = id.name.to_string();
          out.push(ExtractedConstant {
            path: path.to_owned(),
            rendered: format!("{path}: {name} = {value}"),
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
    && name.chars().next().is_some_and(|character| character.is_ascii_uppercase())
    && name.chars().all(|character| {
      character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
    })
}

fn render_rust_scalar_expression(expression: &Expr) -> Option<String> {
  match expression {
    Expr::Lit(literal) => match &literal.lit {
      Lit::Int(i) => Some(i.token().to_string()),
      Lit::Float(f) => Some(f.token().to_string()),
      Lit::Str(s) => Some(s.token().to_string()),
      _ => None,
    },
    Expr::Unary(u) if matches!(u.op, UnOp::Neg(_)) => {
      let inner = render_rust_scalar_expression(&u.expr)?;
      (!inner.starts_with('"')).then(|| format!("-{inner}"))
    }
    _ => None,
  }
}

fn render_ts_scalar_expression(source: &str, expression: &Expression<'_>) -> Option<String> {
  match expression {
    Expression::NumericLiteral(_) | Expression::StringLiteral(_) => {
      Some(slice_span(source, expression.span().start, expression.span().end).to_owned())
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
