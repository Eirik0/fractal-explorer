//! Top-band `mod`/`use` ordering, `rust-mod-sorted` `TextEdit` permutation, `rust-use-prefix`,
//! and tail `#[cfg(test)] mod` verification.

use std::collections::BTreeSet;

use syn::spanned::Spanned;
use syn::{AttrStyle, Attribute, Item, ItemMod, UseTree, Visibility};

use super::attr_order::is_plain_rust_comment_line;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TextEdit};
use crate::rules::has_cfg_test_attrs;
use crate::rules::text_fix::{
  PendingViolation,
  SourceLineCtx,
  claim_attached_comment_start_line,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_slots,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum VisTier {
  Public = 0,
  CrateRestricted = 1,
  Private = 2,
}

pub(super) fn check_import_band_use_prefixes_and_tail_tests(
  ctx: &SourceLineCtx<'_>,
  inner_attrs: &[Attribute],
  items: &[Item],
  external_crates: Option<&BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) {
  let rel = ctx.rel;
  let mut seen_declaration = false;
  let mut mod_entries = Vec::new();
  for (idx, item) in items.iter().enumerate() {
    match item {
      Item::Mod(item_mod) if is_cfg_test_mod(item_mod) => {
        let has_non_test_after =
          items[idx + 1..].iter().any(|later| !matches!(later, Item::Mod(m) if is_cfg_test_mod(m)));
        if has_non_test_after {
          diags.push(Diagnostic::error(
            rel,
            item_mod.ident.span().start().line,
            "rust-tail-tests",
            "`#[cfg(test)] mod` declarations must stay in a contiguous tail band at the end of the file.",
          ));
        }
      }
      Item::Mod(item_mod) => {
        let line = item_mod.ident.span().start().line;
        if seen_declaration {
          diags.push(Diagnostic::error(
            rel,
            line,
            "rust-import-band",
            "`mod` declarations must stay in the top module/import band.",
          ));
        }
        mod_entries.push(ModSortEntry {
          item_idx: idx,
          item_mod,
          tier: classify_vis(&item_mod.vis),
          name: item_mod.ident.to_string(),
          line,
        });
      }
      Item::Use(item_use) => {
        let line = item_use.span().start().line;
        if seen_declaration && !has_cfg_test_attrs(&item_use.attrs) {
          diags.push(Diagnostic::error(
            rel,
            line,
            "rust-import-band",
            "`use` statements must stay in the top module/import band.",
          ));
        }
        if let Some(ext_set) = external_crates {
          check_use_tree_roots(rel, line, &item_use.tree, ext_set, diags);
        }
      }
      Item::Macro(item_macro) if item_macro.ident.is_some() && !seen_declaration => {}
      Item::ExternCrate(_) => {}
      _ => {
        seen_declaration = true;
      }
    }
  }

  validate_mod_sequence_sorted(ctx, inner_attrs, items, &mod_entries, diags);
  for entry in &mod_entries {
    if let Some((_, inner_items)) = &entry.item_mod.content {
      check_nested_mod_sorting(ctx, &entry.item_mod.attrs, inner_items, diags);
    }
  }
}

pub(super) fn classify_vis(vis: &Visibility) -> VisTier {
  match vis {
    Visibility::Public(_) => VisTier::Public,
    Visibility::Restricted(res) => {
      if res.path.is_ident("self") && res.in_token.is_none() {
        VisTier::Private
      } else {
        VisTier::CrateRestricted
      }
    }
    Visibility::Inherited => VisTier::Private,
  }
}

struct ModSortEntry<'a> {
  item_idx: usize,
  item_mod: &'a ItemMod,
  tier: VisTier,
  name: String,
  line: usize,
}

fn check_nested_mod_sorting(
  ctx: &SourceLineCtx<'_>,
  mod_attrs: &[Attribute],
  items: &[Item],
  diags: &mut Vec<Diagnostic>,
) {
  let mut mod_entries = Vec::new();
  for (idx, item) in items.iter().enumerate() {
    if let Item::Mod(item_mod) = item
      && !is_cfg_test_mod(item_mod)
    {
      mod_entries.push(ModSortEntry {
        item_idx: idx,
        item_mod,
        tier: classify_vis(&item_mod.vis),
        name: item_mod.ident.to_string(),
        line: item_mod.ident.span().start().line,
      });
    }
  }
  validate_mod_sequence_sorted(ctx, mod_attrs, items, &mod_entries, diags);
  for entry in &mod_entries {
    if let Some((_, inner_items)) = &entry.item_mod.content {
      check_nested_mod_sorting(ctx, &entry.item_mod.attrs, inner_items, diags);
    }
  }
}

fn validate_mod_sequence_sorted(
  ctx: &SourceLineCtx<'_>,
  enclosing_attrs: &[Attribute],
  items: &[Item],
  mod_entries: &[ModSortEntry<'_>],
  diags: &mut Vec<Diagnostic>,
) {
  if mod_entries.len() < 2 {
    return;
  }
  let source = ctx.source;
  let mut prev_mod: Option<(VisTier, &str, usize)> = None;
  let mut violations: Vec<PendingViolation> = Vec::new();
  for entry in mod_entries {
    if let Some((prev_tier, prev_name, prev_line)) = prev_mod
      && (entry.tier, entry.name.as_str()) < (prev_tier, prev_name)
    {
      let id_range = entry.item_mod.ident.span().byte_range();
      let span = (id_range.start <= id_range.end
        && id_range.end <= source.len()
        && source.is_char_boundary(id_range.start)
        && source.is_char_boundary(id_range.end))
      .then(|| ByteSpan::new(id_range.start, id_range.end));
      violations.push(PendingViolation {
        line: entry.line,
        span,
        message: format!(
          "Out-of-order `mod {}` after `mod {prev_name}` (line {prev_line}); sort non-test `mod` declarations by visibility (`pub` -> `pub(crate)`/`pub(super)` -> private) and alphabetically.",
          entry.name
        ),
      });
    } else {
      prev_mod = Some((entry.tier, entry.name.as_str(), entry.line));
    }
  }
  if violations.is_empty() {
    return;
  }

  let edits = build_mod_sort_edits(ctx, enclosing_attrs, items, mod_entries);
  for violation in violations {
    let mut diag = Diagnostic::error(ctx.rel, violation.line, "rust-mod-sorted", violation.message)
      .with_edits(edits.clone());
    if let Some(sp) = violation.span {
      diag = diag.with_span(sp);
    }
    diags.push(diag);
  }
}

fn build_mod_sort_edits(
  ctx: &SourceLineCtx<'_>,
  enclosing_attrs: &[Attribute],
  items: &[Item],
  mod_entries: &[ModSortEntry<'_>],
) -> Vec<TextEdit> {
  let source = ctx.source;
  let lines = ctx.lines;
  let mut mod_spans = Vec::with_capacity(mod_entries.len());
  let mut line_bounds = Vec::with_capacity(mod_entries.len());
  for entry in mod_entries {
    let range = entry.item_mod.span().byte_range();
    if range.start > range.end
      || range.end > source.len()
      || !source.is_char_boundary(range.start)
      || !source.is_char_boundary(range.end)
    {
      return Vec::new();
    }
    let span = ByteSpan::new(range.start, range.end);
    let end_last = span.end().saturating_sub(1).max(span.start());
    mod_spans.push(span);
    line_bounds.push((lines.line_at_offset(span.start()), lines.line_at_offset(end_last)));
  }
  if mod_spans.windows(2).any(|w| w[0].end() > w[1].start()) {
    return Vec::new();
  }

  let mut order: Vec<usize> = (0..mod_entries.len()).collect();
  order.sort_by(|&a, &b| {
    (mod_entries[a].tier, mod_entries[a].name.as_str())
      .cmp(&(mod_entries[b].tier, mod_entries[b].name.as_str()))
  });

  let line_distinct = line_bounds.windows(2).all(|w| w[0].1 < w[1].0)
    && mod_spans.iter().zip(&line_bounds).all(|(sp, &(s_line, e_line))| {
      let ls = lines.line_start(s_line);
      let le = lines.line_content_end(source, e_line);
      let lead_ok = source[ls..sp.start()].bytes().all(|b| b == b' ' || b == b'\t');
      let tail = source[sp.end().min(le)..le].trim();
      lead_ok && (tail.is_empty() || is_plain_rust_comment_line(tail))
    });

  if !line_distinct {
    return permute_same_line_mods(ctx, &mod_spans, &order);
  }

  let initial_floor = inner_attr_floor_line(ctx, enclosing_attrs);
  permute_line_distinct_mods(ctx, (items, initial_floor), mod_entries, &line_bounds, &order)
}

fn permute_line_distinct_mods(
  ctx: &SourceLineCtx<'_>,
  (items, initial_floor): (&[Item], usize),
  mod_entries: &[ModSortEntry<'_>],
  line_bounds: &[(usize, usize)],
  order: &[usize],
) -> Vec<TextEdit> {
  let source = ctx.source;
  let lines = ctx.lines;
  let mut slots = Vec::with_capacity(mod_entries.len());
  for (k, entry) in mod_entries.iter().enumerate() {
    let (s_line, e_line) = line_bounds[k];
    let floor_line = if entry.item_idx == 0 {
      initial_floor
    } else {
      let prev_end = items[entry.item_idx - 1].span().byte_range().end.min(source.len());
      lines.line_at_offset(prev_end.saturating_sub(1)) + 1
    };
    let unit_start_line = claim_attached_comment_start_line(
      lines,
      source,
      s_line,
      floor_line,
      is_plain_rust_comment_line,
    );
    if unit_start_line > floor_line && !lines.is_blank_line(source, unit_start_line - 1) {
      return Vec::new();
    }
    if k > 0 {
      for gap_line in floor_line..unit_start_line {
        if !lines.is_blank_line(source, gap_line)
          && !is_plain_rust_comment_line(lines.line_text(source, gap_line))
        {
          return Vec::new();
        }
      }
      let has_banner = gap_has_unattached_comment(
        lines,
        source,
        floor_line,
        unit_start_line.saturating_sub(1),
        is_plain_rust_comment_line,
      ) || has_interleaved_unattached_comment(
        ctx,
        items,
        mod_entries[k - 1].item_idx,
        entry.item_idx,
      );
      if has_banner && permutation_crosses_barrier(order, k - 1) {
        return Vec::new();
      }
    }
    slots.push(ByteSpan::new(
      lines.line_start(unit_start_line),
      lines.line_content_end(source, e_line),
    ));
  }

  let sorted_texts: Vec<String> =
    order.iter().map(|&orig| source[slots[orig].start()..slots[orig].end()].to_owned()).collect();
  permute_slots(ctx.rel, source, &slots, &sorted_texts)
}

fn has_interleaved_unattached_comment(
  ctx: &SourceLineCtx<'_>,
  items: &[Item],
  prev_item_idx: usize,
  curr_item_idx: usize,
) -> bool {
  let source = ctx.source;
  let lines = ctx.lines;
  for mid_idx in (prev_item_idx + 1)..curr_item_idx {
    let prev_end = items[mid_idx - 1].span().byte_range().end.min(source.len());
    let mid_floor = lines.line_at_offset(prev_end.saturating_sub(1)) + 1;
    let mid_start = items[mid_idx].span().byte_range().start.min(source.len());
    let mid_start_line = lines.line_at_offset(mid_start);
    let mid_claimed = claim_attached_comment_start_line(
      lines,
      source,
      mid_start_line,
      mid_floor,
      is_plain_rust_comment_line,
    );
    let mut saw_non_blank = false;
    for line_no in mid_floor..mid_claimed {
      if lines.is_blank_line(source, line_no) {
        if saw_non_blank {
          return true;
        }
      } else {
        saw_non_blank = true;
      }
    }
  }
  false
}

fn inner_attr_floor_line(ctx: &SourceLineCtx<'_>, attrs: &[Attribute]) -> usize {
  let mut floor = 1usize;
  for attr in attrs {
    if matches!(attr.style, AttrStyle::Inner(_)) {
      let mut end = attr.span().byte_range().end.min(ctx.source.len());
      let bytes = ctx.source.as_bytes();
      while end > 0 && matches!(bytes[end - 1], b'\r' | b'\n') {
        end -= 1;
      }
      if end > 0 {
        floor = floor.max(ctx.lines.line_at_offset(end - 1) + 1);
      }
    }
  }
  floor
}

fn permute_same_line_mods(
  ctx: &SourceLineCtx<'_>,
  mod_spans: &[ByteSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let first_start = mod_spans[0].start();
  let last_end = mod_spans[mod_spans.len() - 1].end();
  if ctx.source[first_start..last_end].contains("//")
    || ctx.source[first_start..last_end].contains("/*")
  {
    return Vec::new();
  }
  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&idx| ctx.source[mod_spans[idx].start()..mod_spans[idx].end()].to_owned())
    .collect();
  permute_slots(ctx.rel, ctx.source, mod_spans, &sorted_texts)
}

fn check_use_tree_roots(
  rel: &RepoPath,
  line: usize,
  tree: &UseTree,
  external_crates: &BTreeSet<String>,
  diags: &mut Vec<Diagnostic>,
) {
  match tree {
    UseTree::Path(path) => {
      let root = path.ident.to_string();
      if !matches!(root.as_str(), "crate" | "self" | "super") && !external_crates.contains(&root) {
        diags.push(Diagnostic::error(
          rel,
          line,
          "rust-use-prefix",
          format!(
            "Intra-crate `use {root}::...` must start with `crate::`, `self::`, or `super::`."
          ),
        ));
      }
    }
    UseTree::Group(group) => {
      for child in &group.items {
        check_use_tree_roots(rel, line, child, external_crates, diags);
      }
    }
    _ => {}
  }
}

fn is_cfg_test_mod(item_mod: &ItemMod) -> bool {
  has_cfg_test_attrs(&item_mod.attrs)
}

#[cfg(test)]
#[path = "imports_test.rs"]
mod tests;
