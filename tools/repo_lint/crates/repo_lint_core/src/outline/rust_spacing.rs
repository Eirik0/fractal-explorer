//! Rust 1-blank-line item-spacing check across module, `impl`, `trait`, and local `fn` blocks.

use syn::spanned::Spanned;
use syn::{ImplItem, Item, Stmt, TraitItem};

use crate::diagnostics::Diagnostic;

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
  report_line: usize,
  compact_group: Option<CompactRustGroup>,
}

pub(super) fn check_rust_item_spacing(
  rel: &str,
  source: &str,
  parsed: &syn::File,
  diags: &mut Vec<Diagnostic>,
) {
  let lines: Vec<&str> = source.lines().collect();
  check_module_items_spacing(rel, &lines, &parsed.items, diags);
}

fn check_module_items_spacing(
  rel: &str,
  lines: &[&str],
  items: &[Item],
  diags: &mut Vec<Diagnostic>,
) {
  let entries: Vec<SpannedRustItem> = items.iter().map(classify_module_item_spacing).collect();
  check_spanned_sequence(rel, lines, &entries, diags);

  for item in items {
    match item {
      Item::Mod(item_mod) => {
        if let Some((_, inner_items)) = &item_mod.content {
          check_module_items_spacing(rel, lines, inner_items, diags);
        }
      }
      Item::Impl(item_impl) => {
        let impl_entries: Vec<SpannedRustItem> =
          item_impl.items.iter().map(classify_impl_item_spacing).collect();
        check_spanned_sequence(rel, lines, &impl_entries, diags);
        for impl_item in &item_impl.items {
          if let ImplItem::Fn(method) = impl_item {
            check_block_items_spacing(rel, lines, &method.block, diags);
          }
        }
      }
      Item::Trait(item_trait) => {
        let trait_entries: Vec<SpannedRustItem> =
          item_trait.items.iter().map(classify_trait_item_spacing).collect();
        check_spanned_sequence(rel, lines, &trait_entries, diags);
        for trait_item in &item_trait.items {
          if let TraitItem::Fn(method) = trait_item
            && let Some(block) = &method.default
          {
            check_block_items_spacing(rel, lines, block, diags);
          }
        }
      }
      Item::Fn(item_fn) => {
        check_block_items_spacing(rel, lines, &item_fn.block, diags);
      }
      _ => {}
    }
  }
}

fn classify_module_item_spacing(item: &Item) -> SpannedRustItem {
  let span = item.span();
  let start_line = span.start().line;
  let end_line = span.end().line;
  let single_line = start_line == end_line;
  let (report_line, compact_group) = match item {
    Item::Use(_) => (start_line, Some(CompactRustGroup::Use)),
    Item::Mod(m) if m.content.is_none() => {
      (m.ident.span().start().line, Some(CompactRustGroup::ModDecl))
    }
    Item::Const(c) => (c.ident.span().start().line, Some(CompactRustGroup::ConstOrStatic)),
    Item::Static(s) => (s.ident.span().start().line, Some(CompactRustGroup::ConstOrStatic)),
    Item::Type(t) => {
      (t.ident.span().start().line, single_line.then_some(CompactRustGroup::TypeAlias))
    }
    Item::Fn(f) => (f.sig.ident.span().start().line, None),
    Item::Struct(s) => (s.ident.span().start().line, None),
    Item::Enum(e) => (e.ident.span().start().line, None),
    Item::Trait(t) => (t.ident.span().start().line, None),
    Item::Mod(m) => (m.ident.span().start().line, None),
    _ => (start_line, None),
  };
  SpannedRustItem { start_line, end_line, report_line, compact_group }
}

fn classify_impl_item_spacing(item: &ImplItem) -> SpannedRustItem {
  let span = item.span();
  let start_line = span.start().line;
  let end_line = span.end().line;
  let single_line = start_line == end_line;
  let (report_line, compact_group) = match item {
    ImplItem::Const(c) => (c.ident.span().start().line, Some(CompactRustGroup::ConstOrStatic)),
    ImplItem::Type(t) => {
      (t.ident.span().start().line, single_line.then_some(CompactRustGroup::TypeAlias))
    }
    ImplItem::Fn(f) => (f.sig.ident.span().start().line, None),
    _ => (start_line, None),
  };
  SpannedRustItem { start_line, end_line, report_line, compact_group }
}

fn classify_trait_item_spacing(item: &TraitItem) -> SpannedRustItem {
  let span = item.span();
  let start_line = span.start().line;
  let end_line = span.end().line;
  let single_line = start_line == end_line;
  let (report_line, compact_group) = match item {
    TraitItem::Const(c) => {
      (c.ident.span().start().line, single_line.then_some(CompactRustGroup::TraitSignature))
    }
    TraitItem::Type(t) => {
      (t.ident.span().start().line, single_line.then_some(CompactRustGroup::TraitSignature))
    }
    TraitItem::Fn(f) => (
      f.sig.ident.span().start().line,
      (f.default.is_none() && single_line).then_some(CompactRustGroup::TraitSignature),
    ),
    _ => (start_line, None),
  };
  SpannedRustItem { start_line, end_line, report_line, compact_group }
}

fn check_block_items_spacing(
  rel: &str,
  lines: &[&str],
  block: &syn::Block,
  diags: &mut Vec<Diagnostic>,
) {
  let mut prev_fn_end: Option<usize> = None;
  for stmt in &block.stmts {
    if let Stmt::Item(Item::Fn(inner_fn)) = stmt {
      let start_line = inner_fn.span().start().line;
      let end_line = inner_fn.span().end().line;
      let report_line = inner_fn.sig.ident.span().start().line;
      if let Some(prev_end) = prev_fn_end
        && !has_blank_line_between(lines, prev_end, start_line)
      {
        diags.push(Diagnostic::error(
          rel,
          report_line,
          "rust-item-spacing",
          "Separate adjacent Rust functions and items with a blank line.",
        ));
      }
      prev_fn_end = Some(end_line);
      check_block_items_spacing(rel, lines, &inner_fn.block, diags);
    } else {
      prev_fn_end = None;
    }
  }
}

fn check_spanned_sequence(
  rel: &str,
  lines: &[&str],
  entries: &[SpannedRustItem],
  diags: &mut Vec<Diagnostic>,
) {
  for pair in entries.windows(2) {
    let prev = &pair[0];
    let curr = &pair[1];
    let allow_compact = prev.compact_group.is_some() && prev.compact_group == curr.compact_group;
    if !allow_compact && !has_blank_line_between(lines, prev.end_line, curr.start_line) {
      diags.push(Diagnostic::error(
        rel,
        curr.report_line,
        "rust-item-spacing",
        "Separate adjacent Rust functions and items with a blank line.",
      ));
    }
  }
}

fn has_blank_line_between(lines: &[&str], prev_end_line: usize, curr_start_line: usize) -> bool {
  if curr_start_line <= prev_end_line + 1 || prev_end_line >= lines.len() {
    return false;
  }
  let end_idx = (curr_start_line - 1).min(lines.len());
  lines[prev_end_line..end_idx].iter().any(|line| line.trim().is_empty())
}

#[cfg(test)]
#[path = "rust_spacing_test.rs"]
mod tests;
