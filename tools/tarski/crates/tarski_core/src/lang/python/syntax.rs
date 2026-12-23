//! Shared Python 3.15 parser options (`PythonVersion::PY315`) and AST range/span leaf utilities.

use ruff_python_ast::{Expr, ModModule, PySourceType, PythonVersion, Stmt};
use ruff_python_parser::{ParseOptions, Parsed};
use ruff_text_size::TextRange;

use crate::config::line_number_at_offset;
use crate::diagnostics::ByteSpan;

#[must_use]
pub(crate) fn parse_python_315(source: &str) -> Parsed<ModModule> {
  let options = ParseOptions::from(PySourceType::Python).with_target_version(PythonVersion::PY315);
  ruff_python_parser::parse_unchecked(source, options)
    .try_into_module()
    .expect("PySourceType::Python always parses into ModModule")
}

#[must_use]
pub(super) fn line_and_span(source: &str, range: TextRange) -> (usize, ByteSpan) {
  let span = range_to_span(range, source.len());
  let line = line_number_at_offset(source, span.start());
  (line, span)
}

#[must_use]
pub(super) fn range_to_span(range: TextRange, source_len: usize) -> ByteSpan {
  let end = range.end().to_usize().min(source_len);
  let start = range.start().to_usize().min(end);
  ByteSpan::new(start, end)
}

#[must_use]
pub(super) fn tail_attribute_name(expression: &Expr) -> &str {
  match expression {
    Expr::Name(name) => name.id.as_str(),
    Expr::Attribute(attribute) => attribute.attr.as_str(),
    _ => "",
  }
}

#[must_use]
pub(super) fn is_docstring_statement(statement: &Stmt) -> bool {
  matches!(statement, Stmt::Expr(inner) if matches!(&*inner.value, Expr::StringLiteral(_)))
}

#[cfg(test)]
#[path = "syntax_test.rs"]
mod tests;
