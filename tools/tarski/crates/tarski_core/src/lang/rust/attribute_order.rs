//! Rust `rust-attribute-order` outer-attribute rank verifier with deterministic slot-permuted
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
  SourceLineContext,
  claim_attached_comment_start_line,
  detect_newline,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_slots,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum AttributeRank {
  Doc = 0,
  Config = 1,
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

pub(super) fn check_rust_attribute_order(
  context: &SourceLineContext<'_>,
  file: &syn::File,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut visitor = AttributeOrderVisitor { context, diagnostics };
  visitor.visit_file(file);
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

struct AttributeOrderVisitor<'a> {
  context: &'a SourceLineContext<'a>,
  diagnostics: &'a mut Vec<Diagnostic>,
}

impl<'ast> Visit<'ast> for AttributeOrderVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    if let Some(attributes) = outer_item_attributes(item) {
      validate_outer_attribute_slice(self.context, attributes, self.diagnostics);
    }
    syn::visit::visit_item(self, item);
  }

  fn visit_impl_item(&mut self, node: &'ast ImplItem) {
    if let Some(attributes) = outer_impl_item_attributes(node) {
      validate_outer_attribute_slice(self.context, attributes, self.diagnostics);
    }
    syn::visit::visit_impl_item(self, node);
  }

  fn visit_trait_item(&mut self, node: &'ast TraitItem) {
    if let Some(attributes) = outer_trait_item_attributes(node) {
      validate_outer_attribute_slice(self.context, attributes, self.diagnostics);
    }
    syn::visit::visit_trait_item(self, node);
  }

  fn visit_foreign_item(&mut self, node: &'ast ForeignItem) {
    if let Some(attributes) = outer_foreign_item_attributes(node) {
      validate_outer_attribute_slice(self.context, attributes, self.diagnostics);
    }
    syn::visit::visit_foreign_item(self, node);
  }

  fn visit_variant(&mut self, node: &'ast Variant) {
    validate_outer_attribute_slice(self.context, &node.attrs, self.diagnostics);
    syn::visit::visit_variant(self, node);
  }

  fn visit_field(&mut self, node: &'ast Field) {
    validate_outer_attribute_slice(self.context, &node.attrs, self.diagnostics);
    syn::visit::visit_field(self, node);
  }

  fn visit_arm(&mut self, node: &'ast Arm) {
    validate_outer_attribute_slice(self.context, &node.attrs, self.diagnostics);
    syn::visit::visit_arm(self, node);
  }

  fn visit_local(&mut self, node: &'ast Local) {
    validate_outer_attribute_slice(self.context, &node.attrs, self.diagnostics);
    syn::visit::visit_local(self, node);
  }
}

fn validate_outer_attribute_slice(
  context: &SourceLineContext<'_>,
  attributes: &[Attribute],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let outer: Vec<&Attribute> =
    attributes.iter().filter(|attribute| !matches!(attribute.style, AttrStyle::Inner(_))).collect();
  if outer.len() < 2 {
    return;
  }

  let mut previous: Option<(AttributeRank, String, usize)> = None;
  let mut pending: Vec<PendingViolation> = Vec::new();
  for attribute in &outer {
    let line = attribute.span().start().line;
    let span = valid_byte_span(context.source, attribute.span().byte_range());
    let mut ranked = Vec::new();
    for_each_effective_meta(&attribute.meta, &mut |meta| {
      ranked.push(classify_meta_rank(meta));
    });
    for (rank, label) in ranked {
      if let Some((previous_rank, previous_label, previous_line)) = &previous
        && rank < *previous_rank
      {
        pending.push(PendingViolation {
          line,
          span,
          message: format!(
            "Out-of-order attribute `{}` after `{}` (line {previous_line}); order outer attributes as `/// doc` -> `#[cfg]` -> `#[repr]` -> `#[derive]` (+ helpers) -> `#[must_use]` -> `#[inline]` -> `#[target_feature]` -> `#[expect]`.",
            format_attribute_label(&label),
            format_attribute_label(previous_label),
          ),
        });
      } else {
        previous = Some((rank, label, line));
      }
    }
  }

  if pending.is_empty() {
    return;
  }

  let edits = build_outer_attribute_order_edits(context, &outer);
  for violation in pending {
    let mut diagnostic =
      Diagnostic::error(context.path, violation.line, "rust-attribute-order", violation.message)
        .with_edits(edits.clone());
    if let Some(span) = violation.span {
      diagnostic = diagnostic.with_span(span);
    }
    diagnostics.push(diagnostic);
  }
}

struct RankedAttributeSpan {
  span: ByteSpan,
  start_line: usize,
  end_line: usize,
  min_rank: AttributeRank,
  ranks: Vec<AttributeRank>,
}

fn build_outer_attribute_order_edits(
  context: &SourceLineContext<'_>,
  outer: &[&Attribute],
) -> Vec<TextEdit> {
  let mut items = Vec::with_capacity(outer.len());
  for attribute in outer {
    let Some(span) = valid_byte_span(context.source, attribute.span().byte_range()) else {
      return Vec::new();
    };
    let mut ranks = Vec::new();
    for_each_effective_meta(&attribute.meta, &mut |meta| {
      ranks.push(classify_meta_rank(meta).0);
    });
    let Some(&min_rank) = ranks.iter().min() else {
      return Vec::new();
    };
    let end_last = span.end().saturating_sub(1).max(span.start());
    let start_line = context.lines.line_at_offset(span.start());
    let end_line = context.lines.line_at_offset(end_last);
    items.push(RankedAttributeSpan { span, start_line, end_line, min_rank, ranks });
  }

  if items.windows(2).any(|pair| pair[0].span.end() > pair[1].span.start()) {
    return Vec::new();
  }

  let mut order: Vec<usize> = (0..items.len()).collect();
  order.sort_by_key(|&i| items[i].min_rank);

  let sorted_ranks: Vec<AttributeRank> =
    order.iter().flat_map(|&i| items[i].ranks.iter().copied()).collect();
  if sorted_ranks.windows(2).any(|pair| pair[0] > pair[1]) {
    return Vec::new();
  }

  let line_distinct = items.windows(2).all(|pair| pair[0].end_line < pair[1].start_line)
    && items.iter().all(|item| {
      has_clean_attribute_line_boundaries(context, item.span, item.start_line, item.end_line)
    });

  if line_distinct {
    return permute_line_distinct_attributes(context, &items, &order);
  }
  rewrite_shared_line_attributes(context, &items, &order)
}

fn permute_line_distinct_attributes(
  context: &SourceLineContext<'_>,
  items: &[RankedAttributeSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let mut slots = Vec::with_capacity(items.len());
  for (index, item) in items.iter().enumerate() {
    let floor = if index == 0 { 1 } else { items[index - 1].end_line + 1 };
    let unit_start_line = claim_attached_comment_start_line(
      context.lines,
      context.source,
      item.start_line,
      floor,
      is_plain_rust_comment_line,
    );
    if index == 0 && has_attached_multiline_block_comment_above(context, unit_start_line) {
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
      ) && permutation_crosses_barrier(order, index - 1)
      {
        return Vec::new();
      }
    }
    slots.push(ByteSpan::new(
      context.lines.line_start(unit_start_line),
      context.lines.line_content_end(context.source, item.end_line),
    ));
  }

  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&origin| context.source[slots[origin].start()..slots[origin].end()].to_owned())
    .collect();
  permute_slots(context.path, context.source, &slots, &sorted_texts)
}

fn has_attached_multiline_block_comment_above(
  context: &SourceLineContext<'_>,
  unit_start_line: usize,
) -> bool {
  if unit_start_line <= 1 {
    return false;
  }
  let previous_line = unit_start_line - 1;
  if !context.lines.line_text(context.source, previous_line).trim_end().ends_with("*/") {
    return false;
  }
  let prefix = &context.source[..context.lines.line_start(unit_start_line)];
  let comments = scan_rust_comment_spans(prefix);
  let Some(last) = comments.last() else {
    return false;
  };
  let end_last = last.span.end().saturating_sub(1).max(last.span.start());
  last.text.starts_with("/*")
    && last.line < previous_line
    && context.lines.line_at_offset(end_last) == previous_line
}

fn rewrite_shared_line_attributes(
  context: &SourceLineContext<'_>,
  items: &[RankedAttributeSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  for pair in items.windows(2) {
    if !context.source[pair[0].span.end()..pair[1].span.start()]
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
    order.iter().map(|&i| &context.source[items[i].span.start()..items[i].span.end()]).collect();

  if has_clean_attribute_line_boundaries(context, full_span, first.start_line, last.end_line) {
    let newline = detect_newline(context.source);
    let indent = context.lines.line_indent(context.source, first.start_line);
    let separator = format!("{newline}{indent}");
    let replacement = sorted_raw.join(&separator);
    if replacement == context.source[full_span.start()..full_span.end()] {
      return Vec::new();
    }
    return vec![TextEdit::new(context.path, full_span.start(), full_span.end(), replacement)];
  }

  if sorted_raw.iter().any(|raw| raw.trim_start().starts_with("///") || raw.contains('\n')) {
    return Vec::new();
  }
  let replacement = sorted_raw.join(" ");
  if replacement == context.source[full_span.start()..full_span.end()] {
    return Vec::new();
  }
  vec![TextEdit::new(context.path, full_span.start(), full_span.end(), replacement)]
}

fn has_clean_attribute_line_boundaries(
  context: &SourceLineContext<'_>,
  span: ByteSpan,
  start_line: usize,
  end_line: usize,
) -> bool {
  let line_start = context.lines.line_start(start_line);
  if !context.source[line_start..span.start()].bytes().all(|b| b == b' ' || b == b'\t') {
    return false;
  }
  let line_end = context.lines.line_content_end(context.source, end_line);
  let trailing = context.source[span.end().min(line_end)..line_end].trim();
  trailing.is_empty() || is_plain_rust_comment_line(trailing)
}

fn classify_meta_rank(meta: &Meta) -> (AttributeRank, String) {
  let path = meta.path();
  if let Some(identifier) = path.get_ident() {
    let name = identifier.to_string();
    let rank = match name.as_str() {
      "doc" => AttributeRank::Doc,
      "cfg" => AttributeRank::Config,
      "export_name" | "link_section" | "macro_export" | "macro_use" | "no_mangle" | "path"
      | "used" => AttributeRank::LinkageOrPath,
      "repr" => AttributeRank::Repr,
      "derive" => AttributeRank::Derive,
      "must_use" => AttributeRank::MustUse,
      "cold" | "inline" | "track_caller" => AttributeRank::Inline,
      "target_feature" => AttributeRank::TargetFeature,
      "bench" | "test" => AttributeRank::Test,
      "ignore" | "should_panic" => AttributeRank::TestModifier,
      "allow" | "deny" | "expect" | "forbid" | "warn" => AttributeRank::LintControl,
      _ => AttributeRank::DeriveHelper,
    };
    return (rank, name);
  }
  let full =
    path.segments.iter().map(|segment| segment.ident.to_string()).collect::<Vec<_>>().join("::");
  let rank = if path.segments.last().is_some_and(|segment| segment.ident == "test") {
    AttributeRank::Test
  } else {
    AttributeRank::DeriveHelper
  };
  (rank, full)
}

fn format_attribute_label(name: &str) -> String {
  if name == "doc" { "/// doc".to_owned() } else { format!("#[{name}]") }
}

fn outer_item_attributes(item: &Item) -> Option<&[Attribute]> {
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

fn outer_impl_item_attributes(node: &ImplItem) -> Option<&[Attribute]> {
  match node {
    ImplItem::Const(i) => Some(&i.attrs),
    ImplItem::Fn(i) => Some(&i.attrs),
    ImplItem::Macro(i) => Some(&i.attrs),
    ImplItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_trait_item_attributes(node: &TraitItem) -> Option<&[Attribute]> {
  match node {
    TraitItem::Const(i) => Some(&i.attrs),
    TraitItem::Fn(i) => Some(&i.attrs),
    TraitItem::Macro(i) => Some(&i.attrs),
    TraitItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

fn outer_foreign_item_attributes(node: &ForeignItem) -> Option<&[Attribute]> {
  match node {
    ForeignItem::Fn(i) => Some(&i.attrs),
    ForeignItem::Macro(i) => Some(&i.attrs),
    ForeignItem::Static(i) => Some(&i.attrs),
    ForeignItem::Type(i) => Some(&i.attrs),
    _ => None,
  }
}

#[cfg(test)]
#[path = "attribute_order_test.rs"]
mod tests;
