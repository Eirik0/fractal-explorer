//! Rust `#[derive(...)]` alphabetical ordering (`rust-derive-sorted`) with deterministic
//! trivia-preserving `TextEdit` emission.

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Attribute, Path, Token};

use super::attribute_order::{is_plain_rust_comment_line, valid_byte_span};
use crate::diagnostics::{ByteSpan, Diagnostic, TextEdit};
use crate::rules::text_fix::{
  SourceLineContext,
  claim_attached_comment_start_line,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_comma_normalized_slots,
  permute_slots,
};

pub(super) fn check_rust_derives(
  context: &SourceLineContext<'_>,
  file: &syn::File,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut visitor = DeriveCheckVisitor { context, diagnostics };
  visitor.visit_file(file);
}

struct DeriveCheckVisitor<'a> {
  context: &'a SourceLineContext<'a>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for DeriveCheckVisitor<'_> {
  fn visit_attribute(&mut self, attribute: &'ast Attribute) {
    if attribute.path().is_ident("derive")
      && let Ok(paths) = attribute.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
    {
      let names: Vec<String> = paths
        .iter()
        .map(|p| p.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::"))
        .collect();
      if names.windows(2).any(|pair| pair[0] > pair[1]) {
        let attribute_span = valid_byte_span(self.context.source, attribute.span().byte_range());
        let edits = build_derive_sort_edits(self.context, attribute, &paths, &names);
        let mut diagnostic = Diagnostic::error(
          self.context.path,
          attribute.span().start().line,
          "rust-derive-sorted",
          format!("Unsorted `#[derive({})]`; sort traits alphabetically.", names.join(", ")),
        )
        .with_edits(edits);
        if let Some(span) = attribute_span {
          diagnostic = diagnostic.with_span(span);
        }
        self.diagnostics.push(diagnostic);
      }
    }
    syn::visit::visit_attribute(self, attribute);
  }
}

fn build_derive_sort_edits(
  context: &SourceLineContext<'_>,
  attribute: &Attribute,
  paths: &Punctuated<Path, Token![,]>,
  names: &[String],
) -> Vec<TextEdit> {
  let Some(attribute_span) = valid_byte_span(context.source, attribute.span().byte_range()) else {
    return Vec::new();
  };
  let mut path_spans = Vec::with_capacity(paths.len());
  for path in paths {
    let Some(span) = valid_byte_span(context.source, path.span().byte_range()) else {
      return Vec::new();
    };
    path_spans.push(span);
  }
  if path_spans.len() < 2 || path_spans.windows(2).any(|w| w[0].end() > w[1].start()) {
    return Vec::new();
  }

  let raw_attribute = &context.source[attribute_span.start()..attribute_span.end()];
  if !raw_attribute.contains("//") && !raw_attribute.contains("/*") {
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by(|&a, &b| names[a].cmp(&names[b]));
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&i| context.source[path_spans[i].start()..path_spans[i].end()].to_owned())
      .collect();
    return permute_slots(context.path, context.source, &path_spans, &sorted_texts);
  }

  permute_commented_multiline_derive(context, attribute_span, &path_spans, names)
}

fn permute_commented_multiline_derive(
  context: &SourceLineContext<'_>,
  attribute_span: ByteSpan,
  path_spans: &[ByteSpan],
  names: &[String],
) -> Vec<TextEdit> {
  let open_line = context.lines.line_at_offset(attribute_span.start());
  let close_line = context
    .lines
    .line_at_offset(attribute_span.end().saturating_sub(1).max(attribute_span.start()));
  let line_bounds: Vec<(usize, usize)> = path_spans
    .iter()
    .map(|span| {
      let end_last = span.end().saturating_sub(1).max(span.start());
      (context.lines.line_at_offset(span.start()), context.lines.line_at_offset(end_last))
    })
    .collect();
  if line_bounds.first().is_none_or(|b| b.0 <= open_line)
    || line_bounds.last().is_none_or(|b| b.1 >= close_line)
    || line_bounds.windows(2).any(|w| w[0].1 >= w[1].0)
  {
    return Vec::new();
  }

  let mut order: Vec<usize> = (0..names.len()).collect();
  order.sort_by(|&a, &b| names[a].cmp(&names[b]));

  let mut slots = Vec::with_capacity(path_spans.len());
  let mut unit_entries = Vec::with_capacity(path_spans.len());
  for (index, span) in path_spans.iter().enumerate() {
    let (path_start_line, path_end_line) = line_bounds[index];
    let floor = if index == 0 { open_line + 1 } else { line_bounds[index - 1].1 + 1 };
    let unit_start_line = claim_attached_comment_start_line(
      context.lines,
      context.source,
      path_start_line,
      floor,
      is_plain_rust_comment_line,
    );
    if unit_start_line > floor && !context.lines.is_blank_line(context.source, unit_start_line - 1)
    {
      return Vec::new();
    }
    if index > 0 {
      for gap_line in floor..unit_start_line {
        if !context.lines.is_blank_line(context.source, gap_line)
          && !is_plain_rust_comment_line(context.lines.line_text(context.source, gap_line))
        {
          return Vec::new();
        }
      }
      if gap_has_unattached_comment(
        context.lines,
        context.source,
        floor,
        unit_start_line.saturating_sub(1),
        is_plain_rust_comment_line,
      ) && permutation_crosses_barrier(&order, index - 1)
      {
        return Vec::new();
      }
    }
    let slot_start = context.lines.line_start(unit_start_line);
    let slot_end = context.lines.line_content_end(context.source, path_end_line);
    let after_path = &context.source[span.end().min(slot_end)..slot_end];
    let trimmed_after = after_path.trim_start_matches([' ', '\t']);
    let (has_comma, rest_after_comma) =
      trimmed_after.strip_prefix(',').map_or((false, trimmed_after), |rest| (true, rest));
    if !rest_after_comma.trim().is_empty() && !is_plain_rust_comment_line(rest_after_comma.trim()) {
      return Vec::new();
    }
    slots.push(ByteSpan::new(slot_start, slot_end));
    unit_entries.push((
      context.source[slot_start..span.end()].to_owned(),
      has_comma,
      rest_after_comma.to_owned(),
    ));
  }

  permute_comma_normalized_slots(context, &slots, &unit_entries, &order)
}

#[cfg(test)]
#[path = "derives_test.rs"]
mod tests;
