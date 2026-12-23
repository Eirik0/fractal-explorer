//! Top-band `mod`/`use` ordering, `rust-mod-sorted` `TextEdit` permutation, `rust-use-prefix`,
//! and tail `#[cfg(test)] mod` verification.

use std::collections::BTreeSet;

use syn::spanned::Spanned;
use syn::{AttrStyle, Attribute, Item, ItemMod, UseTree, Visibility};

use super::attribute_order::is_plain_rust_comment_line;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TextEdit};
use crate::rules::has_cfg_test_attributes;
use crate::rules::text_fix::{
  PendingViolation,
  SourceLineContext,
  claim_attached_comment_start_line,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_slots,
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum VisibilityTier {
  Public = 0,
  CrateRestricted = 1,
  Private = 2,
}

pub(super) fn check_import_band_use_prefixes_and_tail_tests(
  context: &SourceLineContext<'_>,
  inner_attributes: &[Attribute],
  items: &[Item],
  external_crates: Option<&BTreeSet<String>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let path = context.path;
  let mut seen_declaration = false;
  let mut mod_entries = Vec::new();
  for (index, item) in items.iter().enumerate() {
    match item {
      Item::Mod(item_mod) if is_cfg_test_mod(item_mod) => {
        let has_non_test_after = items[index + 1..]
          .iter()
          .any(|later| !matches!(later, Item::Mod(m) if is_cfg_test_mod(m)));
        if has_non_test_after {
          diagnostics.push(Diagnostic::error(
            path,
            item_mod.ident.span().start().line,
            "rust-tail-tests",
            "`#[cfg(test)] mod` declarations must stay in a contiguous tail band at the end of the file.",
          ));
        }
      }
      Item::Mod(item_mod) => {
        let line = item_mod.ident.span().start().line;
        if seen_declaration {
          diagnostics.push(Diagnostic::error(
            path,
            line,
            "rust-import-band",
            "`mod` declarations must stay in the top module/import band.",
          ));
        }
        mod_entries.push(ModSortEntry {
          item_index: index,
          item_mod,
          tier: classify_visibility(&item_mod.vis),
          name: item_mod.ident.to_string(),
          line,
        });
      }
      Item::Use(item_use) => {
        let line = item_use.span().start().line;
        if seen_declaration && !has_cfg_test_attributes(&item_use.attrs) {
          diagnostics.push(Diagnostic::error(
            path,
            line,
            "rust-import-band",
            "`use` statements must stay in the top module/import band.",
          ));
        }
        if let Some(external_set) = external_crates {
          check_use_tree_roots(path, line, &item_use.tree, external_set, diagnostics);
        }
      }
      Item::Macro(item_macro) if item_macro.ident.is_some() && !seen_declaration => {}
      Item::ExternCrate(_) => {}
      _ => {
        seen_declaration = true;
      }
    }
  }

  validate_mod_sequence_sorted(context, inner_attributes, items, &mod_entries, diagnostics);
  for entry in &mod_entries {
    if let Some((_, inner_items)) = &entry.item_mod.content {
      check_nested_mod_sorting(context, &entry.item_mod.attrs, inner_items, diagnostics);
    }
  }
}

pub(super) fn classify_visibility(visibility: &Visibility) -> VisibilityTier {
  match visibility {
    Visibility::Public(_) => VisibilityTier::Public,
    Visibility::Restricted(restricted) => {
      if restricted.path.is_ident("self") && restricted.in_token.is_none() {
        VisibilityTier::Private
      } else {
        VisibilityTier::CrateRestricted
      }
    }
    Visibility::Inherited => VisibilityTier::Private,
  }
}

struct ModSortEntry<'a> {
  item_index: usize,
  item_mod: &'a ItemMod,
  tier: VisibilityTier,
  name: String,
  line: usize,
}

fn check_nested_mod_sorting(
  context: &SourceLineContext<'_>,
  mod_attributes: &[Attribute],
  items: &[Item],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut mod_entries = Vec::new();
  for (index, item) in items.iter().enumerate() {
    if let Item::Mod(item_mod) = item
      && !is_cfg_test_mod(item_mod)
    {
      mod_entries.push(ModSortEntry {
        item_index: index,
        item_mod,
        tier: classify_visibility(&item_mod.vis),
        name: item_mod.ident.to_string(),
        line: item_mod.ident.span().start().line,
      });
    }
  }
  validate_mod_sequence_sorted(context, mod_attributes, items, &mod_entries, diagnostics);
  for entry in &mod_entries {
    if let Some((_, inner_items)) = &entry.item_mod.content {
      check_nested_mod_sorting(context, &entry.item_mod.attrs, inner_items, diagnostics);
    }
  }
}

fn validate_mod_sequence_sorted(
  context: &SourceLineContext<'_>,
  enclosing_attributes: &[Attribute],
  items: &[Item],
  mod_entries: &[ModSortEntry<'_>],
  diagnostics: &mut Vec<Diagnostic>,
) {
  if mod_entries.len() < 2 {
    return;
  }
  let source = context.source;
  let mut previous_mod: Option<(VisibilityTier, &str, usize)> = None;
  let mut violations: Vec<PendingViolation> = Vec::new();
  for entry in mod_entries {
    if let Some((previous_tier, previous_name, previous_line)) = previous_mod
      && (entry.tier, entry.name.as_str()) < (previous_tier, previous_name)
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
          "Out-of-order `mod {}` after `mod {previous_name}` (line {previous_line}); sort non-test `mod` declarations by visibility (`pub` -> `pub(crate)`/`pub(super)` -> private) and alphabetically.",
          entry.name
        ),
      });
    } else {
      previous_mod = Some((entry.tier, entry.name.as_str(), entry.line));
    }
  }
  if violations.is_empty() {
    return;
  }

  let edits = build_mod_sort_edits(context, enclosing_attributes, items, mod_entries);
  for violation in violations {
    let mut diagnostic =
      Diagnostic::error(context.path, violation.line, "rust-mod-sorted", violation.message)
        .with_edits(edits.clone());
    if let Some(span) = violation.span {
      diagnostic = diagnostic.with_span(span);
    }
    diagnostics.push(diagnostic);
  }
}

fn build_mod_sort_edits(
  context: &SourceLineContext<'_>,
  enclosing_attributes: &[Attribute],
  items: &[Item],
  mod_entries: &[ModSortEntry<'_>],
) -> Vec<TextEdit> {
  let source = context.source;
  let lines = context.lines;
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
    && mod_spans.iter().zip(&line_bounds).all(|(span, &(start_line, end_line))| {
      let line_start = lines.line_start(start_line);
      let line_end = lines.line_content_end(source, end_line);
      let lead_ok = source[line_start..span.start()].bytes().all(|b| b == b' ' || b == b'\t');
      let tail = source[span.end().min(line_end)..line_end].trim();
      lead_ok && (tail.is_empty() || is_plain_rust_comment_line(tail))
    });

  if !line_distinct {
    return permute_same_line_mods(context, &mod_spans, &order);
  }

  let initial_floor = inner_attribute_floor_line(context, enclosing_attributes);
  permute_line_distinct_mods(context, (items, initial_floor), mod_entries, &line_bounds, &order)
}

fn permute_line_distinct_mods(
  context: &SourceLineContext<'_>,
  (items, initial_floor): (&[Item], usize),
  mod_entries: &[ModSortEntry<'_>],
  line_bounds: &[(usize, usize)],
  order: &[usize],
) -> Vec<TextEdit> {
  let source = context.source;
  let lines = context.lines;
  let mut slots = Vec::with_capacity(mod_entries.len());
  for (k, entry) in mod_entries.iter().enumerate() {
    let (start_line, end_line) = line_bounds[k];
    let floor_line = if entry.item_index == 0 {
      initial_floor
    } else {
      let previous_end = items[entry.item_index - 1].span().byte_range().end.min(source.len());
      lines.line_at_offset(previous_end.saturating_sub(1)) + 1
    };
    let unit_start_line = claim_attached_comment_start_line(
      lines,
      source,
      start_line,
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
        context,
        items,
        mod_entries[k - 1].item_index,
        entry.item_index,
      );
      if has_banner && permutation_crosses_barrier(order, k - 1) {
        return Vec::new();
      }
    }
    slots.push(ByteSpan::new(
      lines.line_start(unit_start_line),
      lines.line_content_end(source, end_line),
    ));
  }

  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&origin| source[slots[origin].start()..slots[origin].end()].to_owned())
    .collect();
  permute_slots(context.path, source, &slots, &sorted_texts)
}

fn has_interleaved_unattached_comment(
  context: &SourceLineContext<'_>,
  items: &[Item],
  previous_item_index: usize,
  current_item_index: usize,
) -> bool {
  let source = context.source;
  let lines = context.lines;
  for mid_index in (previous_item_index + 1)..current_item_index {
    let previous_end = items[mid_index - 1].span().byte_range().end.min(source.len());
    let mid_floor = lines.line_at_offset(previous_end.saturating_sub(1)) + 1;
    let mid_start = items[mid_index].span().byte_range().start.min(source.len());
    let mid_start_line = lines.line_at_offset(mid_start);
    let mid_claimed = claim_attached_comment_start_line(
      lines,
      source,
      mid_start_line,
      mid_floor,
      is_plain_rust_comment_line,
    );
    let mut saw_non_blank = false;
    for line_number in mid_floor..mid_claimed {
      if lines.is_blank_line(source, line_number) {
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

fn inner_attribute_floor_line(context: &SourceLineContext<'_>, attributes: &[Attribute]) -> usize {
  let mut floor = 1usize;
  for attribute in attributes {
    if matches!(attribute.style, AttrStyle::Inner(_)) {
      let mut end = attribute.span().byte_range().end.min(context.source.len());
      let bytes = context.source.as_bytes();
      while end > 0 && matches!(bytes[end - 1], b'\r' | b'\n') {
        end -= 1;
      }
      if end > 0 {
        floor = floor.max(context.lines.line_at_offset(end - 1) + 1);
      }
    }
  }
  floor
}

fn permute_same_line_mods(
  context: &SourceLineContext<'_>,
  mod_spans: &[ByteSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let first_start = mod_spans[0].start();
  let last_end = mod_spans[mod_spans.len() - 1].end();
  if context.source[first_start..last_end].contains("//")
    || context.source[first_start..last_end].contains("/*")
  {
    return Vec::new();
  }
  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&i| context.source[mod_spans[i].start()..mod_spans[i].end()].to_owned())
    .collect();
  permute_slots(context.path, context.source, mod_spans, &sorted_texts)
}

fn check_use_tree_roots(
  path: &RepoPath,
  line: usize,
  tree: &UseTree,
  external_crates: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  match tree {
    UseTree::Path(use_path) => {
      let root = use_path.ident.to_string();
      if !matches!(root.as_str(), "crate" | "self" | "super") && !external_crates.contains(&root) {
        diagnostics.push(Diagnostic::error(
          path,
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
        check_use_tree_roots(path, line, child, external_crates, diagnostics);
      }
    }
    _ => {}
  }
}

fn is_cfg_test_mod(item_mod: &ItemMod) -> bool {
  has_cfg_test_attributes(&item_mod.attrs)
}

#[cfg(test)]
#[path = "imports_test.rs"]
mod tests;
