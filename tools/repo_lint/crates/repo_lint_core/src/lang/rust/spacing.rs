//! Rust 1-blank-line item-spacing check across module, `impl`, `trait`, and local `fn` blocks.

use syn::spanned::Spanned;
use syn::{ImplItem, Item, Stmt, TraitItem};

use crate::diagnostics::{ByteSpan, Diagnostic};
use crate::rules::text_fix::{SourceLineCtx, blank_line_insertion_edit};

#[derive(Clone, Copy, Eq, PartialEq)]
enum CompactRustGroup {
  Use,
  ModDecl,
  ConstOrStatic,
  TypeAlias,
  TraitSignature,
}

struct SpannedRustItem {
  start_line: usize,
  end_line: usize,
  start_offset: usize,
  end_offset: usize,
  report_line: usize,
  report_span: ByteSpan,
  compact_group: Option<CompactRustGroup>,
}

struct SpacingCtx<'a> {
  src: &'a SourceLineCtx<'a>,
  comment_spans: &'a [ByteSpan],
  diags: &'a mut Vec<Diagnostic>,
}

pub(super) fn check_rust_item_spacing(
  src: &SourceLineCtx<'_>,
  comment_spans: &[ByteSpan],
  parsed: &syn::File,
  diags: &mut Vec<Diagnostic>,
) {
  let mut ctx = SpacingCtx { src, comment_spans, diags };
  check_module_items_spacing(&mut ctx, &parsed.items);
}

fn check_module_items_spacing(ctx: &mut SpacingCtx<'_>, items: &[Item]) {
  let entries: Vec<SpannedRustItem> =
    items.iter().map(|it| classify_module_item_spacing(ctx.src.source, it)).collect();
  check_spanned_sequence(ctx, &entries);

  for item in items {
    match item {
      Item::Mod(item_mod) => {
        if let Some((_, inner_items)) = &item_mod.content {
          check_module_items_spacing(ctx, inner_items);
        }
      }
      Item::Impl(item_impl) => {
        let impl_entries: Vec<SpannedRustItem> =
          item_impl.items.iter().map(|it| classify_impl_item_spacing(ctx.src.source, it)).collect();
        check_spanned_sequence(ctx, &impl_entries);
        for impl_item in &item_impl.items {
          if let ImplItem::Fn(method) = impl_item {
            check_block_items_spacing(ctx, &method.block);
          }
        }
      }
      Item::Trait(item_trait) => {
        let trait_entries: Vec<SpannedRustItem> = item_trait
          .items
          .iter()
          .map(|it| classify_trait_item_spacing(ctx.src.source, it))
          .collect();
        check_spanned_sequence(ctx, &trait_entries);
        for trait_item in &item_trait.items {
          if let TraitItem::Fn(method) = trait_item
            && let Some(block) = &method.default
          {
            check_block_items_spacing(ctx, block);
          }
        }
      }
      Item::Fn(item_fn) => {
        check_block_items_spacing(ctx, &item_fn.block);
      }
      _ => {}
    }
  }
}

fn classify_module_item_spacing(source: &str, item: &Item) -> SpannedRustItem {
  let span = item.span();
  let (start_offset, end_offset) = clamp_range(source, span.byte_range());
  let start_line = span.start().line;
  let end_line = span.end().line;
  let single_line = start_line == end_line;
  let (report_span_raw, compact_group) = match item {
    Item::Use(_) => (span, Some(CompactRustGroup::Use)),
    Item::Mod(m) if m.content.is_none() => (m.ident.span(), Some(CompactRustGroup::ModDecl)),
    Item::Const(c) => (c.ident.span(), Some(CompactRustGroup::ConstOrStatic)),
    Item::Static(s) => (s.ident.span(), Some(CompactRustGroup::ConstOrStatic)),
    Item::Type(t) => (t.ident.span(), single_line.then_some(CompactRustGroup::TypeAlias)),
    Item::Fn(f) => (f.sig.ident.span(), None),
    Item::Struct(s) => (s.ident.span(), None),
    Item::Enum(e) => (e.ident.span(), None),
    Item::Trait(t) => (t.ident.span(), None),
    Item::Mod(m) => (m.ident.span(), None),
    _ => (span, None),
  };
  let (rep_start, rep_end) = clamp_range(source, report_span_raw.byte_range());
  SpannedRustItem {
    start_line,
    end_line,
    start_offset,
    end_offset,
    report_line: report_span_raw.start().line,
    report_span: ByteSpan::new(rep_start, rep_end),
    compact_group,
  }
}

fn classify_impl_item_spacing(source: &str, item: &ImplItem) -> SpannedRustItem {
  let span = item.span();
  let (start_offset, end_offset) = clamp_range(source, span.byte_range());
  let start_line = span.start().line;
  let end_line = span.end().line;
  let single_line = start_line == end_line;
  let (report_span_raw, compact_group) = match item {
    ImplItem::Const(c) => (c.ident.span(), Some(CompactRustGroup::ConstOrStatic)),
    ImplItem::Type(t) => (t.ident.span(), single_line.then_some(CompactRustGroup::TypeAlias)),
    ImplItem::Fn(f) => (f.sig.ident.span(), None),
    _ => (span, None),
  };
  let (rep_start, rep_end) = clamp_range(source, report_span_raw.byte_range());
  SpannedRustItem {
    start_line,
    end_line,
    start_offset,
    end_offset,
    report_line: report_span_raw.start().line,
    report_span: ByteSpan::new(rep_start, rep_end),
    compact_group,
  }
}

fn classify_trait_item_spacing(source: &str, item: &TraitItem) -> SpannedRustItem {
  let span = item.span();
  let (start_offset, end_offset) = clamp_range(source, span.byte_range());
  let start_line = span.start().line;
  let end_line = span.end().line;
  let single_line = start_line == end_line;
  let (report_span_raw, compact_group) = match item {
    TraitItem::Const(c) => {
      (c.ident.span(), single_line.then_some(CompactRustGroup::TraitSignature))
    }
    TraitItem::Type(t) => (t.ident.span(), single_line.then_some(CompactRustGroup::TraitSignature)),
    TraitItem::Fn(f) => (
      f.sig.ident.span(),
      (f.default.is_none() && single_line).then_some(CompactRustGroup::TraitSignature),
    ),
    _ => (span, None),
  };
  let (rep_start, rep_end) = clamp_range(source, report_span_raw.byte_range());
  SpannedRustItem {
    start_line,
    end_line,
    start_offset,
    end_offset,
    report_line: report_span_raw.start().line,
    report_span: ByteSpan::new(rep_start, rep_end),
    compact_group,
  }
}

fn check_block_items_spacing(ctx: &mut SpacingCtx<'_>, block: &syn::Block) {
  let mut prev_fn: Option<(usize, usize)> = None;
  for stmt in &block.stmts {
    if let Stmt::Item(Item::Fn(inner_fn)) = stmt {
      let span = inner_fn.span();
      let start_line = span.start().line;
      let end_line = span.end().line;
      let (start_offset, end_offset) = clamp_range(ctx.src.source, span.byte_range());
      let report_line = inner_fn.sig.ident.span().start().line;
      let (rep_s, rep_e) = clamp_range(ctx.src.source, inner_fn.sig.ident.span().byte_range());
      if let Some((prev_end_line, prev_end_off)) = prev_fn
        && !ctx.src.lines.has_blank_line_between(ctx.src.source, prev_end_line, start_line)
      {
        let edit =
          blank_line_insertion_edit(ctx.src, prev_end_off, start_offset, ctx.comment_spans);
        ctx.diags.push(
          Diagnostic::error(
            ctx.src.rel,
            report_line,
            "rust-item-spacing",
            "Separate adjacent Rust functions and items with a blank line.",
          )
          .with_span(ByteSpan::new(rep_s, rep_e))
          .with_edit(edit),
        );
      }
      prev_fn = Some((end_line, end_offset));
      check_block_items_spacing(ctx, &inner_fn.block);
    } else {
      prev_fn = None;
    }
  }
}

fn check_spanned_sequence(ctx: &mut SpacingCtx<'_>, entries: &[SpannedRustItem]) {
  for pair in entries.windows(2) {
    let prev = &pair[0];
    let curr = &pair[1];
    let allow_compact = prev.compact_group.is_some() && prev.compact_group == curr.compact_group;
    if !allow_compact
      && !ctx.src.lines.has_blank_line_between(ctx.src.source, prev.end_line, curr.start_line)
    {
      let edit =
        blank_line_insertion_edit(ctx.src, prev.end_offset, curr.start_offset, ctx.comment_spans);
      ctx.diags.push(
        Diagnostic::error(
          ctx.src.rel,
          curr.report_line,
          "rust-item-spacing",
          "Separate adjacent Rust functions and items with a blank line.",
        )
        .with_span(curr.report_span)
        .with_edit(edit),
      );
    }
  }
}

fn clamp_range(source: &str, range: std::ops::Range<usize>) -> (usize, usize) {
  let start = source.floor_char_boundary(range.start.min(source.len()));
  let end = source.floor_char_boundary(range.end.min(source.len())).max(start);
  (start, end)
}

#[cfg(test)]
#[path = "spacing_test.rs"]
mod tests;
