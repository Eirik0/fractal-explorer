//! `ts-declaration-spacing`: enforce a blank line around functions, classes, methods, multi-line
//! types, and function-valued lambdas while keeping compact 1-line declarations grouped.

use oxc_ast::ast::{
  ArrowFunctionBody,
  BlockStatement,
  ClassBody,
  ClassElement,
  Declaration,
  ExportDefaultDeclarationKind,
  Expression,
  FunctionBody,
  ModuleDeclaration,
  Program,
  Statement,
  VariableDeclaration,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};

use super::queries::{property_key_name, ts_diagnostic, unwrap_type_expression};
use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::rules::text_fix::{LineIndex, SourceLineContext, blank_line_insertion_edit};

const RULE: &str = "ts-declaration-spacing";

#[derive(Clone, Copy, Eq, PartialEq)]
enum SiblingTier {
  Compact,
  Import,
  Overload,
  Spaced,
}

struct ClassifiedSibling {
  span: Span,
  start_line: usize,
  end_line: usize,
  tier: SiblingTier,
  overload_key: Option<String>,
}

/// Run `ts-declaration-spacing` across `program`.
pub(super) fn check(
  path: &RepoPath,
  source: &str,
  program: &Program<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let line_index = LineIndex::new(source);
  let comment_spans: Vec<ByteSpan> = program
    .comments
    .iter()
    .map(|c| {
      let start = usize::try_from(c.span.start).unwrap_or(0).min(source.len());
      let end = usize::try_from(c.span.end).unwrap_or(start).min(source.len());
      ByteSpan::new(start, end.max(start))
    })
    .collect();
  let mut visitor = DeclarationSpacingVisitor {
    path,
    source,
    line_index: &line_index,
    comment_spans: &comment_spans,
    diagnostics,
  };
  visitor.visit_program(program);
}

struct DeclarationSpacingVisitor<'a> {
  path: &'a RepoPath,
  source: &'a str,
  line_index: &'a LineIndex,
  comment_spans: &'a [ByteSpan],
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for DeclarationSpacingVisitor<'_> {
  fn visit_program(&mut self, it: &Program<'a>) {
    let items: Vec<ClassifiedSibling> =
      it.body.iter().map(|statement| classify_program_statement(self.source, statement)).collect();
    self.check_siblings(
      &items,
      "Separate top-level declarations, functions, and lambdas with a blank line.",
    );
    walk::walk_program(self, it);
  }

  fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
    let items: Vec<ClassifiedSibling> =
      it.body.iter().map(|statement| classify_block_statement(self.source, statement)).collect();
    self.check_siblings(
      &items,
      "Separate local function and multi-line lambda declarations with a blank line.",
    );
    walk::walk_block_statement(self, it);
  }

  fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
    let items: Vec<ClassifiedSibling> = it
      .statements
      .iter()
      .map(|statement| classify_block_statement(self.source, statement))
      .collect();
    self.check_siblings(
      &items,
      "Separate local function and multi-line lambda declarations with a blank line.",
    );
    walk::walk_function_body(self, it);
  }

  fn visit_class_body(&mut self, it: &ClassBody<'a>) {
    let items: Vec<ClassifiedSibling> =
      it.body.iter().map(|element| classify_class_element(self.source, element)).collect();
    self.check_siblings(
      &items,
      "Separate class methods, constructor(), multi-line fields, and lambda fields with a blank line.",
    );
    walk::walk_class_body(self, it);
  }
}

impl DeclarationSpacingVisitor<'_> {
  fn check_siblings(&mut self, items: &[ClassifiedSibling], message: &str) {
    for pair in items.windows(2) {
      let previous = &pair[0];
      let current = &pair[1];
      if requires_blank_line(previous, current)
        && !self.line_index.has_blank_line_between(
          self.source,
          previous.end_line,
          current.start_line,
        )
      {
        let previous_end = usize::try_from(previous.span.end).unwrap_or(0).min(self.source.len());
        let current_start = usize::try_from(current.span.start).unwrap_or(0).min(self.source.len());
        let source_context =
          SourceLineContext { path: self.path, source: self.source, lines: self.line_index };
        let edit = blank_line_insertion_edit(
          &source_context,
          previous_end,
          current_start,
          self.comment_spans,
        );
        self.diagnostics.push(
          ts_diagnostic(self.path, self.source, current.span, RULE, message.to_owned())
            .with_edit(edit),
        );
      }
    }
  }
}

fn requires_blank_line(previous: &ClassifiedSibling, current: &ClassifiedSibling) -> bool {
  if previous.tier == SiblingTier::Import && current.tier == SiblingTier::Import {
    return false;
  }
  if previous.tier == SiblingTier::Overload
    && previous.overload_key.is_some()
    && previous.overload_key == current.overload_key
  {
    return false;
  }
  previous.tier != SiblingTier::Compact || current.tier != SiblingTier::Compact
}

fn classify_program_statement(source: &str, statement: &Statement<'_>) -> ClassifiedSibling {
  let span = statement.span();
  let (start_line, end_line) = span_lines(source, span);

  if let Some(module_declaration) = statement.as_module_declaration() {
    match module_declaration {
      ModuleDeclaration::ImportDeclaration(_) => {
        return ClassifiedSibling {
          span,
          start_line,
          end_line,
          tier: SiblingTier::Import,
          overload_key: None,
        };
      }
      ModuleDeclaration::ExportDeclaration(exp) => {
        let (tier, key) = classify_top_level_declaration(&exp.declaration, start_line, end_line);
        return ClassifiedSibling { span, start_line, end_line, tier, overload_key: key };
      }
      ModuleDeclaration::ExportDefaultDeclaration(default_export) => {
        let (tier, key) = match &default_export.declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
            let key = function.id.as_ref().map(|id| id.name.to_string());
            let tier =
              if function.body.is_none() { SiblingTier::Overload } else { SiblingTier::Spaced };
            (tier, key)
          }
          ExportDefaultDeclarationKind::ClassDeclaration(_) => (SiblingTier::Spaced, None),
          _ => (SiblingTier::Compact, None),
        };
        return ClassifiedSibling { span, start_line, end_line, tier, overload_key: key };
      }
      _ => {}
    }
    return ClassifiedSibling {
      span,
      start_line,
      end_line,
      tier: SiblingTier::Compact,
      overload_key: None,
    };
  }

  let (tier, key) =
    statement.as_declaration().map_or((SiblingTier::Compact, None), |declaration| {
      classify_top_level_declaration(declaration, start_line, end_line)
    });
  ClassifiedSibling { span, start_line, end_line, tier, overload_key: key }
}

fn classify_top_level_declaration(
  declaration: &Declaration<'_>,
  start_line: usize,
  end_line: usize,
) -> (SiblingTier, Option<String>) {
  match declaration {
    Declaration::FunctionDeclaration(function) => {
      let key = function.id.as_ref().map(|id| id.name.to_string());
      let tier = if function.body.is_none() { SiblingTier::Overload } else { SiblingTier::Spaced };
      (tier, key)
    }
    Declaration::ClassDeclaration(_) => (SiblingTier::Spaced, None),
    Declaration::VariableDeclaration(variable_declaration) => {
      let tier = if has_callable_declarator(variable_declaration, false) {
        SiblingTier::Spaced
      } else {
        SiblingTier::Compact
      };
      (tier, None)
    }
    Declaration::TSInterfaceDeclaration(_) | Declaration::TSTypeAliasDeclaration(_) => {
      let tier = if start_line == end_line { SiblingTier::Compact } else { SiblingTier::Spaced };
      (tier, None)
    }
    _ => (SiblingTier::Compact, None),
  }
}

fn classify_block_statement(source: &str, statement: &Statement<'_>) -> ClassifiedSibling {
  let span = statement.span();
  let (start_line, end_line) = span_lines(source, span);
  let (tier, key) = match statement {
    Statement::FunctionDeclaration(function) => {
      let key = function.id.as_ref().map(|id| id.name.to_string());
      let tier = if function.body.is_none() { SiblingTier::Overload } else { SiblingTier::Spaced };
      (tier, key)
    }
    Statement::ClassDeclaration(_) => (SiblingTier::Spaced, None),
    Statement::VariableDeclaration(variable_declaration)
      if has_callable_declarator(variable_declaration, true) =>
    {
      (SiblingTier::Spaced, None)
    }
    _ => (SiblingTier::Compact, None),
  };
  ClassifiedSibling { span, start_line, end_line, tier, overload_key: key }
}

fn classify_class_element(source: &str, element: &ClassElement<'_>) -> ClassifiedSibling {
  let span = element.span();
  let (start_line, end_line) = span_lines(source, span);
  match element {
    ClassElement::MethodDefinition(method) => {
      let key = property_key_name(&method.key).map(|(name, _)| name);
      let is_overload = method.value.body.is_none();
      ClassifiedSibling {
        span,
        start_line,
        end_line,
        tier: if is_overload { SiblingTier::Overload } else { SiblingTier::Spaced },
        overload_key: key,
      }
    }
    ClassElement::StaticBlock(_) => ClassifiedSibling {
      span,
      start_line,
      end_line,
      tier: SiblingTier::Spaced,
      overload_key: None,
    },
    ClassElement::PropertyDefinition(property) => {
      let spaced = start_line != end_line
        || property.value.as_ref().is_some_and(|v| is_callable_initializer(v, false));
      ClassifiedSibling {
        span,
        start_line,
        end_line,
        tier: if spaced { SiblingTier::Spaced } else { SiblingTier::Compact },
        overload_key: None,
      }
    }
    ClassElement::AccessorProperty(accessor) => {
      let spaced = start_line != end_line
        || accessor.value.as_ref().is_some_and(|v| is_callable_initializer(v, false));
      ClassifiedSibling {
        span,
        start_line,
        end_line,
        tier: if spaced { SiblingTier::Spaced } else { SiblingTier::Compact },
        overload_key: None,
      }
    }
    ClassElement::TSIndexSignature(_) => ClassifiedSibling {
      span,
      start_line,
      end_line,
      tier: SiblingTier::Compact,
      overload_key: None,
    },
  }
}

fn has_callable_declarator(
  variable_declaration: &VariableDeclaration<'_>,
  require_block_body: bool,
) -> bool {
  variable_declaration
    .declarations
    .iter()
    .any(|d| d.init.as_ref().is_some_and(|init| is_callable_initializer(init, require_block_body)))
}

fn is_callable_initializer(raw_init: &Expression<'_>, require_block_body: bool) -> bool {
  match unwrap_type_expression(raw_init) {
    Expression::FunctionExpression(_) => true,
    Expression::ArrowFunctionExpression(arrow) => {
      !require_block_body || matches!(arrow.body, ArrowFunctionBody::FunctionBody(_))
    }
    _ => false,
  }
}

fn span_lines(source: &str, span: Span) -> (usize, usize) {
  let start = usize::try_from(span.start).unwrap_or(0).min(source.len());
  let end_raw = usize::try_from(span.end).unwrap_or(start).min(source.len());
  let end_inclusive = if end_raw > start { source.floor_char_boundary(end_raw - 1) } else { start };
  (line_number_at_offset(source, start), line_number_at_offset(source, end_inclusive))
}

#[cfg(test)]
#[path = "declaration_spacing_test.rs"]
mod tests;
