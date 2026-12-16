//! Rust `rust-attr-order` outer-attribute rank verifier with deterministic slot-permuted
//! `TextEdit` emission.

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{
  Arm,
  AttrStyle,
  Attribute,
  Field,
  ForeignItem,
  ImplItem,
  Item,
  Local,
  Meta,
  Token,
  TraitItem,
  Variant,
};

use crate::diagnostics::{ByteSpan, Diagnostic, TextEdit};
use crate::rules::comments::scan_rust_comment_spans;
use crate::rules::text_fix::{
  PendingViolation,
  SourceLineCtx,
  claim_attached_comment_start_line,
  detect_newline,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_slots,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum AttrRank {
  Doc = 0,
  Cfg = 1,
  LinkageOrPath = 2,
  Repr = 3,
  Derive = 4,
  DeriveHelper = 5,
  MustUse = 6,
  Inline = 7,
  TargetFeature = 8,
  Test = 9,
  TestModifier = 10,
  LintControl = 11,
}

pub(super) fn check_rust_attr_order(
  ctx: &SourceLineCtx<'_>,
  file: &syn::File,
  diags: &mut Vec<Diagnostic>,
) {
  let mut attr_visitor = AttrOrderVisitor { ctx, diags };
  attr_visitor.visit_file(file);
}

pub(super) fn for_each_effective_meta(meta: &Meta, f: &mut impl FnMut(&Meta)) {
  if meta.path().is_ident("cfg_attr") {
    if let Meta::List(list) = meta
      && let Ok(nested) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
    {
      for inner in nested.iter().skip(1) {
        for_each_effective_meta(inner, f);
      }
    }
  } else {
    f(meta);
  }
}

pub(super) fn is_plain_rust_comment_line(line: &str) -> bool {
  let trimmed = line.trim();
  if trimmed.starts_with("//") {
    let is_outer_doc = trimmed.starts_with("///") && !trimmed.starts_with("////");
    let is_inner_doc = trimmed.starts_with("//!");
    return !is_outer_doc && !is_inner_doc;
  }
  if trimmed.starts_with("/*") && trimmed.ends_with("*/") && trimmed.len() >= 4 {
    let is_outer_block_doc = trimmed.starts_with("/**") && !trimmed.starts_with("/***");
    let is_inner_block_doc = trimmed.starts_with("/*!");
    let inner = &trimmed[2..trimmed.len() - 2];
    return !is_outer_block_doc && !is_inner_block_doc && !inner.contains("*/");
  }
  false
}

pub(super) const fn valid_byte_span(
  source: &str,
  range: std::ops::Range<usize>,
) -> Option<ByteSpan> {
  if range.start <= range.end
    && range.end <= source.len()
    && source.is_char_boundary(range.start)
    && source.is_char_boundary(range.end)
  {
    let mut end = range.end;
    let bytes = source.as_bytes();
    while end > range.start && matches!(bytes[end - 1], b'\r' | b'\n') {
      end -= 1;
    }
    Some(ByteSpan::new(range.start, end))
  } else {
    None
  }
}

struct AttrOrderVisitor<'a> {
  ctx: &'a SourceLineCtx<'a>,
  diags: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for AttrOrderVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    if let Some(attrs) = outer_item_attrs(item) {
      validate_outer_attr_slice(self.ctx, attrs, self.diags);
    }
    syn::visit::visit_item(self, item);
  }

  fn visit_impl_item(&mut self, node: &'ast ImplItem) {
    if let Some(attrs) = outer_impl_item_attrs(node) {
      validate_outer_attr_slice(self.ctx, attrs, self.diags);
    }
    syn::visit::visit_impl_item(self, node);
  }

  fn visit_trait_item(&mut self, node: &'ast TraitItem) {
    if let Some(attrs) = outer_trait_item_attrs(node) {
      validate_outer_attr_slice(self.ctx, attrs, self.diags);
    }
    syn::visit::visit_trait_item(self, node);
  }

  fn visit_foreign_item(&mut self, node: &'ast ForeignItem) {
    if let Some(attrs) = outer_foreign_item_attrs(node) {
      validate_outer_attr_slice(self.ctx, attrs, self.diags);
    }
    syn::visit::visit_foreign_item(self, node);
  }

  fn visit_variant(&mut self, node: &'ast Variant) {
    validate_outer_attr_slice(self.ctx, &node.attrs, self.diags);
    syn::visit::visit_variant(self, node);
  }

  fn visit_field(&mut self, node: &'ast Field) {
    validate_outer_attr_slice(self.ctx, &node.attrs, self.diags);
    syn::visit::visit_field(self, node);
  }

  fn visit_arm(&mut self, node: &'ast Arm) {
    validate_outer_attr_slice(self.ctx, &node.attrs, self.diags);
    syn::visit::visit_arm(self, node);
  }

  fn visit_local(&mut self, node: &'ast Local) {
    validate_outer_attr_slice(self.ctx, &node.attrs, self.diags);
    syn::visit::visit_local(self, node);
  }
}

fn validate_outer_attr_slice(
  ctx: &SourceLineCtx<'_>,
  attrs: &[Attribute],
  diags: &mut Vec<Diagnostic>,
) {
  let outer: Vec<&Attribute> =
    attrs.iter().filter(|attr| !matches!(attr.style, AttrStyle::Inner(_))).collect();
  if outer.len() < 2 {
    return;
  }

  let mut prev: Option<(AttrRank, String, usize)> = None;
  let mut pending: Vec<PendingViolation> = Vec::new();
  for attr in &outer {
    let line = attr.span().start().line;
    let span = valid_byte_span(ctx.source, attr.span().byte_range());
    let mut ranked = Vec::new();
    for_each_effective_meta(&attr.meta, &mut |meta| {
      ranked.push(classify_meta_rank(meta));
    });
    for (rank, label) in ranked {
      if let Some((prev_rank, prev_label, prev_line)) = &prev
        && rank < *prev_rank
      {
        pending.push(PendingViolation {
          line,
          span,
          message: format!(
            "Out-of-order attribute `{}` after `{}` (line {prev_line}); order outer attributes as `/// doc` -> `#[cfg]` -> `#[repr]` -> `#[derive]` (+ helpers) -> `#[must_use]` -> `#[inline]` -> `#[target_feature]` -> `#[expect]`.",
            format_attr_label(&label),
            format_attr_label(prev_label),
          ),
        });
      } else {
        prev = Some((rank, label, line));
      }
    }
  }

  if pending.is_empty() {
    return;
  }

  let edits = build_outer_attr_order_edits(ctx, &outer);
  for violation in pending {
    let mut diag = Diagnostic::error(ctx.rel, violation.line, "rust-attr-order", violation.message)
      .with_edits(edits.clone());
    if let Some(sp) = violation.span {
      diag = diag.with_span(sp);
    }
    diags.push(diag);
  }
}

struct RankedAttrSpan {
  span: ByteSpan,
  start_line: usize,
  end_line: usize,
  min_rank: AttrRank,
  ranks: Vec<AttrRank>,
}

fn build_outer_attr_order_edits(ctx: &SourceLineCtx<'_>, outer: &[&Attribute]) -> Vec<TextEdit> {
  let mut items = Vec::with_capacity(outer.len());
  for attr in outer {
    let Some(span) = valid_byte_span(ctx.source, attr.span().byte_range()) else {
      return Vec::new();
    };
    let mut ranks = Vec::new();
    for_each_effective_meta(&attr.meta, &mut |meta| {
      ranks.push(classify_meta_rank(meta).0);
    });
    let Some(&min_rank) = ranks.iter().min() else {
      return Vec::new();
    };
    let end_last = span.end().saturating_sub(1).max(span.start());
    let start_line = ctx.lines.line_at_offset(span.start());
    let end_line = ctx.lines.line_at_offset(end_last);
    items.push(RankedAttrSpan { span, start_line, end_line, min_rank, ranks });
  }

  if items.windows(2).any(|pair| pair[0].span.end() > pair[1].span.start()) {
    return Vec::new();
  }

  let mut order: Vec<usize> = (0..items.len()).collect();
  order.sort_by_key(|&idx| items[idx].min_rank);

  let sorted_ranks: Vec<AttrRank> =
    order.iter().flat_map(|&idx| items[idx].ranks.iter().copied()).collect();
  if sorted_ranks.windows(2).any(|pair| pair[0] > pair[1]) {
    return Vec::new();
  }

  let line_distinct = items.windows(2).all(|pair| pair[0].end_line < pair[1].start_line)
    && items
      .iter()
      .all(|it| has_clean_attr_line_boundaries(ctx, it.span, it.start_line, it.end_line));

  if line_distinct {
    return permute_line_distinct_attrs(ctx, &items, &order);
  }
  rewrite_shared_line_attrs(ctx, &items, &order)
}

fn permute_line_distinct_attrs(
  ctx: &SourceLineCtx<'_>,
  items: &[RankedAttrSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let mut slots = Vec::with_capacity(items.len());
  for (idx, item) in items.iter().enumerate() {
    let floor = if idx == 0 { 1 } else { items[idx - 1].end_line + 1 };
    let unit_start_line = claim_attached_comment_start_line(
      ctx.lines,
      ctx.source,
      item.start_line,
      floor,
      is_plain_rust_comment_line,
    );
    if idx == 0 && has_attached_multiline_block_comment_above(ctx, unit_start_line) {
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
      ) && permutation_crosses_barrier(order, idx - 1)
      {
        return Vec::new();
      }
    }
    slots.push(ByteSpan::new(
      ctx.lines.line_start(unit_start_line),
      ctx.lines.line_content_end(ctx.source, item.end_line),
    ));
  }

  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&orig| ctx.source[slots[orig].start()..slots[orig].end()].to_owned())
    .collect();
  permute_slots(ctx.rel, ctx.source, &slots, &sorted_texts)
}

fn has_attached_multiline_block_comment_above(
  ctx: &SourceLineCtx<'_>,
  unit_start_line: usize,
) -> bool {
  if unit_start_line <= 1 {
    return false;
  }
  let prev_line = unit_start_line - 1;
  if !ctx.lines.line_text(ctx.source, prev_line).trim_end().ends_with("*/") {
    return false;
  }
  let prefix = &ctx.source[..ctx.lines.line_start(unit_start_line)];
  let comments = scan_rust_comment_spans(prefix);
  let Some(last) = comments.last() else {
    return false;
  };
  let end_last = last.span.end().saturating_sub(1).max(last.span.start());
  last.text.starts_with("/*")
    && last.line < prev_line
    && ctx.lines.line_at_offset(end_last) == prev_line
}

fn rewrite_shared_line_attrs(
  ctx: &SourceLineCtx<'_>,
  items: &[RankedAttrSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  for pair in items.windows(2) {
    if !ctx.source[pair[0].span.end()..pair[1].span.start()]
      .bytes()
      .all(|b| b.is_ascii_whitespace())
    {
      return Vec::new();
    }
  }
  let (Some(first), Some(last)) = (items.first(), items.last()) else {
    return Vec::new();
  };
  let full_span = ByteSpan::new(first.span.start(), last.span.end());
  let sorted_raw: Vec<&str> =
    order.iter().map(|&idx| &ctx.source[items[idx].span.start()..items[idx].span.end()]).collect();

  if has_clean_attr_line_boundaries(ctx, full_span, first.start_line, last.end_line) {
    let nl = detect_newline(ctx.source);
    let indent = ctx.lines.line_indent(ctx.source, first.start_line);
    let sep = format!("{nl}{indent}");
    let replacement = sorted_raw.join(&sep);
    if replacement == ctx.source[full_span.start()..full_span.end()] {
      return Vec::new();
    }
    return vec![TextEdit::new(ctx.rel, full_span.start(), full_span.end(), replacement)];
  }

  if sorted_raw.iter().any(|raw| raw.trim_start().starts_with("///") || raw.contains('\n')) {
    return Vec::new();
  }
  let replacement = sorted_raw.join(" ");
  if replacement == ctx.source[full_span.start()..full_span.end()] {
    return Vec::new();
  }
  vec![TextEdit::new(ctx.rel, full_span.start(), full_span.end(), replacement)]
}

fn has_clean_attr_line_boundaries(
  ctx: &SourceLineCtx<'_>,
  span: ByteSpan,
  start_line: usize,
  end_line: usize,
) -> bool {
  let line_start = ctx.lines.line_start(start_line);
  if !ctx.source[line_start..span.start()].bytes().all(|b| b == b' ' || b == b'\t') {
    return false;
  }
  let line_end = ctx.lines.line_content_end(ctx.source, end_line);
  let trailing = ctx.source[span.end().min(line_end)..line_end].trim();
  trailing.is_empty() || is_plain_rust_comment_line(trailing)
}

fn classify_meta_rank(meta: &Meta) -> (AttrRank, String) {
  let path = meta.path();
  if let Some(ident) = path.get_ident() {
    let name = ident.to_string();
    let rank = match name.as_str() {
      "doc" => AttrRank::Doc,
      "cfg" => AttrRank::Cfg,
      "export_name" | "link_section" | "macro_export" | "macro_use" | "no_mangle" | "path"
      | "used" => AttrRank::LinkageOrPath,
      "repr" => AttrRank::Repr,
      "derive" => AttrRank::Derive,
      "must_use" => AttrRank::MustUse,
      "cold" | "inline" | "track_caller" => AttrRank::Inline,
      "target_feature" => AttrRank::TargetFeature,
      "bench" | "test" => AttrRank::Test,
      "ignore" | "should_panic" => AttrRank::TestModifier,
      "allow" | "deny" | "expect" | "forbid" | "warn" => AttrRank::LintControl,
      _ => AttrRank::DeriveHelper,
    };
    return (rank, name);
  }
  let full = path.segments.iter().map(|seg| seg.ident.to_string()).collect::<Vec<_>>().join("::");
  let rank = if path.segments.last().is_some_and(|seg| seg.ident == "test") {
    AttrRank::Test
  } else {
    AttrRank::DeriveHelper
  };
  (rank, full)
}

fn format_attr_label(name: &str) -> String {
  if name == "doc" { "/// doc".to_owned() } else { format!("#[{name}]") }
}

fn outer_item_attrs(item: &Item) -> Option<&[Attribute]> {
  match item {
    Item::Const(i) => Some(&i.attrs),
    Item::Enum(i) => Some(&i.attrs),
    Item::ExternCrate(i) => Some(&i.attrs),
    Item::Fn(i) => Some(&i.attrs),
    Item::ForeignMod(i) => Some(&i.attrs),
    Item::Impl(i) => Some(&i.attrs),
    Item::Macro(i) => Some(&i.attrs),
    Item::Mod(i) => Some(&i.attrs),
    Item::Static(i) => Some(&i.attrs),
    Item::Struct(i) => Some(&i.attrs),
    Item::Trait(i) => Some(&i.attrs),
    Item::TraitAlias(i) => Some(&i.attrs),
    Item::Type(i) => Some(&i.attrs),
    Item::Union(i) => Some(&i.attrs),
    Item::Use(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_impl_item_attrs(node: &ImplItem) -> Option<&[Attribute]> {
  match node {
    ImplItem::Const(i) => Some(&i.attrs),
    ImplItem::Fn(i) => Some(&i.attrs),
    ImplItem::Macro(i) => Some(&i.attrs),
    ImplItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_trait_item_attrs(node: &TraitItem) -> Option<&[Attribute]> {
  match node {
    TraitItem::Const(i) => Some(&i.attrs),
    TraitItem::Fn(i) => Some(&i.attrs),
    TraitItem::Macro(i) => Some(&i.attrs),
    TraitItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_foreign_item_attrs(node: &ForeignItem) -> Option<&[Attribute]> {
  match node {
    ForeignItem::Fn(i) => Some(&i.attrs),
    ForeignItem::Macro(i) => Some(&i.attrs),
    ForeignItem::Static(i) => Some(&i.attrs),
    ForeignItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

#[cfg(test)]
#[path = "attr_order_test.rs"]
mod tests;
