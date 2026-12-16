//! Rust `#[derive(...)]` alphabetical ordering (`rust-derive-sorted`) with deterministic
//! trivia-preserving `TextEdit` emission.

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Attribute, Path, Token};

use super::attr_order::{is_plain_rust_comment_line, valid_byte_span};
use crate::diagnostics::{ByteSpan, Diagnostic, TextEdit};
use crate::rules::text_fix::{
  SourceLineCtx,
  claim_attached_comment_start_line,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_comma_normalized_slots,
  permute_slots,
};

pub(super) fn check_rust_derives(
  ctx: &SourceLineCtx<'_>,
  file: &syn::File,
  diags: &mut Vec<Diagnostic>,
) {
  let mut visitor = DeriveCheckVisitor { ctx, diags };
  visitor.visit_file(file);
}

struct DeriveCheckVisitor<'a> {
  ctx: &'a SourceLineCtx<'a>,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for DeriveCheckVisitor<'_> {
  fn visit_attribute(&mut self, attr: &'ast Attribute) {
    if attr.path().is_ident("derive")
      && let Ok(paths) = attr.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
    {
      let names: Vec<String> = paths
        .iter()
        .map(|p| p.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::"))
        .collect();
      if names.windows(2).any(|pair| pair[0] > pair[1]) {
        let attr_span = valid_byte_span(self.ctx.source, attr.span().byte_range());
        let edits = build_derive_sort_edits(self.ctx, attr, &paths, &names);
        let mut diag = Diagnostic::error(
          self.ctx.rel,
          attr.span().start().line,
          "rust-derive-sorted",
          format!("Unsorted `#[derive({})]`; sort traits alphabetically.", names.join(", ")),
        )
        .with_edits(edits);
        if let Some(sp) = attr_span {
          diag = diag.with_span(sp);
        }
        self.diags.push(diag);
      }
    }
    syn::visit::visit_attribute(self, attr);
  }
}

fn build_derive_sort_edits(
  ctx: &SourceLineCtx<'_>,
  attr: &Attribute,
  paths: &Punctuated<Path, Token![,]>,
  names: &[String],
) -> Vec<TextEdit> {
  let Some(attr_span) = valid_byte_span(ctx.source, attr.span().byte_range()) else {
    return Vec::new();
  };
  let mut path_spans = Vec::with_capacity(paths.len());
  for path in paths {
    let Some(sp) = valid_byte_span(ctx.source, path.span().byte_range()) else {
      return Vec::new();
    };
    path_spans.push(sp);
  }
  if path_spans.len() < 2 || path_spans.windows(2).any(|w| w[0].end() > w[1].start()) {
    return Vec::new();
  }

  let raw_attr = &ctx.source[attr_span.start()..attr_span.end()];
  if !raw_attr.contains("//") && !raw_attr.contains("/*") {
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by(|&a, &b| names[a].cmp(&names[b]));
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&idx| ctx.source[path_spans[idx].start()..path_spans[idx].end()].to_owned())
      .collect();
    return permute_slots(ctx.rel, ctx.source, &path_spans, &sorted_texts);
  }

  permute_commented_multiline_derive(ctx, attr_span, &path_spans, names)
}

fn permute_commented_multiline_derive(
  ctx: &SourceLineCtx<'_>,
  attr_span: ByteSpan,
  path_spans: &[ByteSpan],
  names: &[String],
) -> Vec<TextEdit> {
  let open_line = ctx.lines.line_at_offset(attr_span.start());
  let close_line =
    ctx.lines.line_at_offset(attr_span.end().saturating_sub(1).max(attr_span.start()));
  let line_bounds: Vec<(usize, usize)> = path_spans
    .iter()
    .map(|sp| {
      let end_last = sp.end().saturating_sub(1).max(sp.start());
      (ctx.lines.line_at_offset(sp.start()), ctx.lines.line_at_offset(end_last))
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
  for (idx, sp) in path_spans.iter().enumerate() {
    let (p_start_line, p_end_line) = line_bounds[idx];
    let floor = if idx == 0 { open_line + 1 } else { line_bounds[idx - 1].1 + 1 };
    let unit_start_line = claim_attached_comment_start_line(
      ctx.lines,
      ctx.source,
      p_start_line,
      floor,
      is_plain_rust_comment_line,
    );
    if unit_start_line > floor && !ctx.lines.is_blank_line(ctx.source, unit_start_line - 1) {
      return Vec::new();
    }
    if idx > 0 {
      for gap_line in floor..unit_start_line {
        if !ctx.lines.is_blank_line(ctx.source, gap_line)
          && !is_plain_rust_comment_line(ctx.lines.line_text(ctx.source, gap_line))
        {
          return Vec::new();
        }
      }
      if gap_has_unattached_comment(
        ctx.lines,
        ctx.source,
        floor,
        unit_start_line.saturating_sub(1),
        is_plain_rust_comment_line,
      ) && permutation_crosses_barrier(&order, idx - 1)
      {
        return Vec::new();
      }
    }
    let slot_start = ctx.lines.line_start(unit_start_line);
    let slot_end = ctx.lines.line_content_end(ctx.source, p_end_line);
    let after_path = &ctx.source[sp.end().min(slot_end)..slot_end];
    let trimmed_after = after_path.trim_start_matches([' ', '\t']);
    let (has_comma, rest_after_comma) =
      trimmed_after.strip_prefix(',').map_or((false, trimmed_after), |rest| (true, rest));
    if !rest_after_comma.trim().is_empty() && !is_plain_rust_comment_line(rest_after_comma.trim()) {
      return Vec::new();
    }
    slots.push(ByteSpan::new(slot_start, slot_end));
    unit_entries.push((
      ctx.source[slot_start..sp.end()].to_owned(),
      has_comma,
      rest_after_comma.to_owned(),
    ));
  }

  permute_comma_normalized_slots(ctx, &slots, &unit_entries, &order)
}

#[cfg(test)]
#[path = "derives_test.rs"]
mod tests;
