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

use super::queries::{property_key_name, ts_diag, unwrap_type_expr};
use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::rules::text_fix::{LineIndex, SourceLineCtx, blank_line_insertion_edit};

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
  rel: &RepoPath,
  source: &str,
  program: &Program<'_>,
  diags: &mut Vec<Diagnostic>,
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
    rel,
    source,
    line_index: &line_index,
    comment_spans: &comment_spans,
    diags,
  };
  visitor.visit_program(program);
}

struct DeclarationSpacingVisitor<'a> {
  rel: &'a RepoPath,
  source: &'a str,
  line_index: &'a LineIndex,
  comment_spans: &'a [ByteSpan],
  diags: &'a mut Vec<Diagnostic>,
}

impl<'a> Visit<'a> for DeclarationSpacingVisitor<'_> {
  fn visit_program(&mut self, it: &Program<'a>) {
    let items: Vec<ClassifiedSibling> =
      it.body.iter().map(|stmt| classify_program_stmt(self.source, stmt)).collect();
    self.check_siblings(
      &items,
      "Separate top-level declarations, functions, and lambdas with a blank line.",
    );
    walk::walk_program(self, it);
  }

  fn visit_block_statement(&mut self, it: &BlockStatement<'a>) {
    let items: Vec<ClassifiedSibling> =
      it.body.iter().map(|stmt| classify_block_stmt(self.source, stmt)).collect();
    self.check_siblings(
      &items,
      "Separate local function and multi-line lambda declarations with a blank line.",
    );
    walk::walk_block_statement(self, it);
  }

  fn visit_function_body(&mut self, it: &FunctionBody<'a>) {
    let items: Vec<ClassifiedSibling> =
      it.statements.iter().map(|stmt| classify_block_stmt(self.source, stmt)).collect();
    self.check_siblings(
      &items,
      "Separate local function and multi-line lambda declarations with a blank line.",
    );
    walk::walk_function_body(self, it);
  }

  fn visit_class_body(&mut self, it: &ClassBody<'a>) {
    let items: Vec<ClassifiedSibling> =
      it.body.iter().map(|elem| classify_class_elem(self.source, elem)).collect();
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
      let prev = &pair[0];
      let curr = &pair[1];
      if requires_blank_line(prev, curr)
        && !self.line_index.has_blank_line_between(self.source, prev.end_line, curr.start_line)
      {
        let prev_end = usize::try_from(prev.span.end).unwrap_or(0).min(self.source.len());
        let curr_start = usize::try_from(curr.span.start).unwrap_or(0).min(self.source.len());
        let src_ctx = SourceLineCtx { rel: self.rel, source: self.source, lines: self.line_index };
        let edit = blank_line_insertion_edit(&src_ctx, prev_end, curr_start, self.comment_spans);
        self.diags.push(
          ts_diag(self.rel, self.source, curr.span, RULE, message.to_owned()).with_edit(edit),
        );
      }
    }
  }
}

fn requires_blank_line(prev: &ClassifiedSibling, curr: &ClassifiedSibling) -> bool {
  if prev.tier == SiblingTier::Import && curr.tier == SiblingTier::Import {
    return false;
  }
  if prev.tier == SiblingTier::Overload
    && prev.overload_key.is_some()
    && prev.overload_key == curr.overload_key
  {
    return false;
  }
  prev.tier != SiblingTier::Compact || curr.tier != SiblingTier::Compact
}

fn classify_program_stmt(source: &str, stmt: &Statement<'_>) -> ClassifiedSibling {
  let span = stmt.span();
  let (start_line, end_line) = span_lines(source, span);

  if let Some(mod_decl) = stmt.as_module_declaration() {
    match mod_decl {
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
        let (tier, key) = classify_top_level_decl(&exp.declaration, start_line, end_line);
        return ClassifiedSibling { span, start_line, end_line, tier, overload_key: key };
      }
      ModuleDeclaration::ExportDefaultDeclaration(def_exp) => {
        let (tier, key) = match &def_exp.declaration {
          ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
            let key = func.id.as_ref().map(|id| id.name.to_string());
            let tier =
              if func.body.is_none() { SiblingTier::Overload } else { SiblingTier::Spaced };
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

  let (tier, key) = stmt.as_declaration().map_or((SiblingTier::Compact, None), |decl| {
    classify_top_level_decl(decl, start_line, end_line)
  });
  ClassifiedSibling { span, start_line, end_line, tier, overload_key: key }
}

fn classify_top_level_decl(
  decl: &Declaration<'_>,
  start_line: usize,
  end_line: usize,
) -> (SiblingTier, Option<String>) {
  match decl {
    Declaration::FunctionDeclaration(func) => {
      let key = func.id.as_ref().map(|id| id.name.to_string());
      let tier = if func.body.is_none() { SiblingTier::Overload } else { SiblingTier::Spaced };
      (tier, key)
    }
    Declaration::ClassDeclaration(_) => (SiblingTier::Spaced, None),
    Declaration::VariableDeclaration(var_decl) => {
      let tier = if has_callable_declarator(var_decl, false) {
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

fn classify_block_stmt(source: &str, stmt: &Statement<'_>) -> ClassifiedSibling {
  let span = stmt.span();
  let (start_line, end_line) = span_lines(source, span);
  let (tier, key) = match stmt {
    Statement::FunctionDeclaration(func) => {
      let key = func.id.as_ref().map(|id| id.name.to_string());
      let tier = if func.body.is_none() { SiblingTier::Overload } else { SiblingTier::Spaced };
      (tier, key)
    }
    Statement::ClassDeclaration(_) => (SiblingTier::Spaced, None),
    Statement::VariableDeclaration(var_decl) if has_callable_declarator(var_decl, true) => {
      (SiblingTier::Spaced, None)
    }
    _ => (SiblingTier::Compact, None),
  };
  ClassifiedSibling { span, start_line, end_line, tier, overload_key: key }
}

fn classify_class_elem(source: &str, elem: &ClassElement<'_>) -> ClassifiedSibling {
  let span = elem.span();
  let (start_line, end_line) = span_lines(source, span);
  match elem {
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
    ClassElement::PropertyDefinition(prop) => {
      let spaced = start_line != end_line
        || prop.value.as_ref().is_some_and(|v| is_callable_initializer(v, false));
      ClassifiedSibling {
        span,
        start_line,
        end_line,
        tier: if spaced { SiblingTier::Spaced } else { SiblingTier::Compact },
        overload_key: None,
      }
    }
    ClassElement::AccessorProperty(acc) => {
      let spaced = start_line != end_line
        || acc.value.as_ref().is_some_and(|v| is_callable_initializer(v, false));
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

fn has_callable_declarator(var_decl: &VariableDeclaration<'_>, require_block_body: bool) -> bool {
  var_decl
    .declarations
    .iter()
    .any(|d| d.init.as_ref().is_some_and(|init| is_callable_initializer(init, require_block_body)))
}

fn is_callable_initializer(raw_init: &Expression<'_>, require_block_body: bool) -> bool {
  match unwrap_type_expr(raw_init) {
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
