//! Deterministic `TextEdit` builders for `config-sorted` across Cargo lint tables, `.clippy.toml`,
//! `.oxlintrc.json`, `repo_lint.toml`, `project.toml`, and `tools/dictionaries/*.txt`.

use std::collections::BTreeSet;

use super::toml_scan::{is_toml_comment_line, scan_toml_array_string_tokens};
use crate::diagnostics::{ByteSpan, TextEdit};
use crate::rules::text_fix::{
  LineIndex,
  SourceLineCtx,
  claim_attached_comment_start_line,
  claim_spanned_comment_start_line,
  detect_newline,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_comma_normalized_slots,
  permute_slots,
};

pub(super) struct CargoLintEntry {
  pub(super) key: String,
  pub(super) start_line: usize,
  pub(super) end_line: usize,
  pub(super) band: u8,
}

pub(super) struct JsoncPropSpan {
  pub(super) key: String,
  pub(super) prop_span: ByteSpan,
}

pub(super) struct TomlTableBlock {
  pub(super) sort_key: String,
  pub(super) header_line: usize,
  pub(super) body_end_line: usize,
}

pub(super) fn build_cargo_section_edits(
  ctx: &SourceLineCtx<'_>,
  header_line: usize,
  entries: &[CargoLintEntry],
) -> Vec<TextEdit> {
  if entries.len() < 2 {
    return Vec::new();
  }
  let raw = ctx.source;
  let lines = ctx.lines;
  let mut order: Vec<usize> = (0..entries.len()).collect();
  order.sort_by(|&a, &b| {
    (entries[a].band, entries[a].key.as_str()).cmp(&(entries[b].band, entries[b].key.as_str()))
  });

  let mut slots = Vec::with_capacity(entries.len());
  let mut has_any_unattached_comment = false;

  for (idx, entry) in entries.iter().enumerate() {
    let floor = if idx == 0 { header_line + 1 } else { entries[idx - 1].end_line + 1 };
    let unit_start =
      claim_attached_comment_start_line(lines, raw, entry.start_line, floor, is_toml_comment_line);
    if idx > 0
      && gap_has_unattached_comment(
        lines,
        raw,
        floor,
        unit_start.saturating_sub(1),
        is_toml_comment_line,
      )
    {
      has_any_unattached_comment = true;
      if permutation_crosses_barrier(&order, idx - 1) {
        return Vec::new();
      }
    }
    slots.push(ByteSpan::new(
      lines.line_start(unit_start),
      lines.line_content_end(raw, entry.end_line),
    ));
  }

  if has_any_unattached_comment {
    let sorted_texts: Vec<String> =
      order.iter().map(|&orig| raw[slots[orig].start()..slots[orig].end()].to_owned()).collect();
    return permute_slots(ctx.rel, raw, &slots, &sorted_texts);
  }

  let nl = detect_newline(raw);
  let mut band0 = Vec::new();
  let mut band1 = Vec::new();
  for &orig in &order {
    let slice = &raw[slots[orig].start()..slots[orig].end()];
    if entries[orig].band == 0 {
      band0.push(slice);
    } else {
      band1.push(slice);
    }
  }
  let replacement = match (band0.is_empty(), band1.is_empty()) {
    (false, false) => format!("{}{nl}{nl}{}", band0.join(nl), band1.join(nl)),
    (false, true) => band0.join(nl),
    (true, _) => band1.join(nl),
  };

  let full_start = slots[0].start();
  let full_end = slots[slots.len() - 1].end();
  if raw[full_start..full_end] == replacement {
    return Vec::new();
  }
  vec![TextEdit::new(ctx.rel, full_start, full_end, replacement)]
}

pub(super) fn build_toml_table_array_edits(
  ctx: &SourceLineCtx<'_>,
  blocks: &[TomlTableBlock],
  all_header_lines: &[usize],
) -> Vec<TextEdit> {
  if blocks.len() < 2 {
    return Vec::new();
  }
  let raw = ctx.source;
  let lines = ctx.lines;
  let mut order: Vec<usize> = (0..blocks.len()).collect();
  order.sort_by(|&a, &b| blocks[a].sort_key.cmp(&blocks[b].sort_key));

  let mut slots = Vec::with_capacity(blocks.len());
  for (idx, block) in blocks.iter().enumerate() {
    let prev_header_end = all_header_lines
      .iter()
      .copied()
      .filter(|&hl| hl < block.header_line)
      .max()
      .map_or(1, |hl| hl + 1);
    let prev_same_end = if idx == 0 { 1 } else { blocks[idx - 1].body_end_line + 1 };
    let floor = prev_header_end.max(prev_same_end);
    let unit_start =
      claim_attached_comment_start_line(lines, raw, block.header_line, floor, is_toml_comment_line);

    if idx > 0 {
      let adjacent_in_file = !all_header_lines
        .iter()
        .any(|&hl| hl > blocks[idx - 1].header_line && hl < block.header_line);
      if adjacent_in_file
        && gap_has_unattached_comment(
          lines,
          raw,
          blocks[idx - 1].body_end_line + 1,
          unit_start.saturating_sub(1),
          is_toml_comment_line,
        )
        && permutation_crosses_barrier(&order, idx - 1)
      {
        return Vec::new();
      }
    }

    slots.push(ByteSpan::new(
      lines.line_start(unit_start),
      lines.line_content_end(raw, block.body_end_line),
    ));
  }

  if slots.windows(2).any(|w| w[0].end() > w[1].start()) {
    return Vec::new();
  }
  let sorted_texts: Vec<String> =
    order.iter().map(|&orig| raw[slots[orig].start()..slots[orig].end()].to_owned()).collect();
  permute_slots(ctx.rel, raw, &slots, &sorted_texts)
}

pub(super) fn build_toml_string_array_edits(
  ctx: &SourceLineCtx<'_>,
  array_span: ByteSpan,
  decoded_items: &[&str],
) -> Vec<TextEdit> {
  if decoded_items.len() < 2 {
    return Vec::new();
  }
  let raw = ctx.source;
  let token_spans = scan_toml_array_string_tokens(raw, array_span);
  if token_spans.len() != decoded_items.len() {
    return Vec::new();
  }

  let mut order: Vec<usize> = (0..decoded_items.len()).collect();
  order.sort_by(|&a, &b| decoded_items[a].cmp(decoded_items[b]));

  let open_line = ctx.lines.line_at_offset(array_span.start());
  let close_line =
    ctx.lines.line_at_offset(array_span.end().saturating_sub(1).max(array_span.start()));

  if open_line == close_line {
    if raw[array_span.start()..array_span.end()].contains('#') {
      return Vec::new();
    }
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&idx| raw[token_spans[idx].start()..token_spans[idx].end()].to_owned())
      .collect();
    return permute_slots(ctx.rel, raw, &token_spans, &sorted_texts);
  }

  permute_multiline_toml_array(ctx, (open_line, close_line), &token_spans, &order)
}

pub(super) fn build_jsonc_object_sort_edits(
  ctx: &SourceLineCtx<'_>,
  obj_span: ByteSpan,
  props: &[JsoncPropSpan],
  comment_spans: &[ByteSpan],
) -> Vec<TextEdit> {
  if props.len() < 2 {
    return Vec::new();
  }
  let raw = ctx.source;
  let mut order: Vec<usize> = (0..props.len()).collect();
  order.sort_by(|&a, &b| props[a].key.cmp(&props[b].key));

  let open_line = ctx.lines.line_at_offset(obj_span.start());
  let close_line = ctx.lines.line_at_offset(obj_span.end().saturating_sub(1).max(obj_span.start()));

  if open_line == close_line {
    let inner = &raw[obj_span.start()..obj_span.end()];
    if inner.contains("//") || inner.contains("/*") {
      return Vec::new();
    }
    let slots: Vec<ByteSpan> = props.iter().map(|p| p.prop_span).collect();
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&orig| raw[props[orig].prop_span.start()..props[orig].prop_span.end()].to_owned())
      .collect();
    return permute_slots(ctx.rel, raw, &slots, &sorted_texts);
  }

  permute_multiline_jsonc_props(ctx, (open_line, close_line), props, comment_spans, &order)
}

pub(super) fn build_dictionary_sort_edits(rel: &str, raw: &str) -> Vec<TextEdit> {
  let lines = LineIndex::new(raw);
  let nl = detect_newline(raw);
  let mut first_word_line: Option<usize> = None;
  let mut words = BTreeSet::new();

  for line_no in 1..=lines.line_count() {
    let trimmed = lines.line_text(raw, line_no).trim();
    if trimmed.is_empty() {
      continue;
    }
    if trimmed.starts_with('#') {
      if first_word_line.is_some() {
        return Vec::new();
      }
      continue;
    }
    if first_word_line.is_none() {
      first_word_line = Some(line_no);
    }
    words.insert(trimmed.to_owned());
  }

  let Some(start_line) = first_word_line else {
    return Vec::new();
  };
  let start_offset = lines.line_start(start_line);
  let had_trailing_newline = raw.ends_with('\n');
  let mut sorted: String = words.into_iter().collect::<Vec<_>>().join(nl);
  if had_trailing_newline {
    sorted.push_str(nl);
  }
  if raw[start_offset..] == sorted {
    return Vec::new();
  }
  vec![TextEdit::new(rel, start_offset, raw.len(), sorted)]
}

fn permute_multiline_toml_array(
  ctx: &SourceLineCtx<'_>,
  bracket_lines: (usize, usize),
  token_spans: &[ByteSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let (open_line, close_line) = bracket_lines;
  let raw = ctx.source;
  let lines = ctx.lines;
  let elem_lines: Vec<(usize, usize)> = token_spans
    .iter()
    .map(|sp| {
      let end_last = sp.end().saturating_sub(1).max(sp.start());
      (lines.line_at_offset(sp.start()), lines.line_at_offset(end_last))
    })
    .collect();
  if elem_lines[0].0 <= open_line
    || elem_lines[elem_lines.len() - 1].1 >= close_line
    || elem_lines.windows(2).any(|w| w[0].1 >= w[1].0)
  {
    return Vec::new();
  }

  let mut slots = Vec::with_capacity(token_spans.len());
  let mut parts = Vec::with_capacity(token_spans.len());
  for (idx, sp) in token_spans.iter().enumerate() {
    let (s_line, e_line) = elem_lines[idx];
    let floor = if idx == 0 { open_line + 1 } else { elem_lines[idx - 1].1 + 1 };
    let unit_start =
      claim_attached_comment_start_line(lines, raw, s_line, floor, is_toml_comment_line);
    if idx > 0
      && gap_has_unattached_comment(
        lines,
        raw,
        floor,
        unit_start.saturating_sub(1),
        is_toml_comment_line,
      )
      && permutation_crosses_barrier(order, idx - 1)
    {
      return Vec::new();
    }
    let slot_start = lines.line_start(unit_start);
    let slot_end = lines.line_content_end(raw, e_line);
    let after_tok = &raw[sp.end().min(slot_end)..slot_end];
    let trimmed = after_tok.trim_start_matches([' ', '\t']);
    let (has_comma, suffix) =
      trimmed.strip_prefix(',').map_or((false, trimmed), |rest| (true, rest));
    if !suffix.trim().is_empty() && !is_toml_comment_line(suffix) {
      return Vec::new();
    }
    slots.push(ByteSpan::new(slot_start, slot_end));
    parts.push((raw[slot_start..sp.end()].to_owned(), has_comma, suffix.to_owned()));
  }

  permute_comma_normalized_slots(ctx, &slots, &parts, order)
}

fn permute_multiline_jsonc_props(
  ctx: &SourceLineCtx<'_>,
  brace_lines: (usize, usize),
  props: &[JsoncPropSpan],
  comment_spans: &[ByteSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let (open_line, close_line) = brace_lines;
  let raw = ctx.source;
  let lines = ctx.lines;
  let prop_lines: Vec<(usize, usize)> = props
    .iter()
    .map(|p| {
      let end_last = p.prop_span.end().saturating_sub(1).max(p.prop_span.start());
      (lines.line_at_offset(p.prop_span.start()), lines.line_at_offset(end_last))
    })
    .collect();
  if prop_lines[0].0 <= open_line
    || prop_lines[prop_lines.len() - 1].1 >= close_line
    || prop_lines.windows(2).any(|w| w[0].1 >= w[1].0)
  {
    return Vec::new();
  }

  let mut slots = Vec::with_capacity(props.len());
  let mut parts = Vec::with_capacity(props.len());
  for (idx, prop) in props.iter().enumerate() {
    let (s_line, e_line) = prop_lines[idx];
    let floor = if idx == 0 { open_line + 1 } else { prop_lines[idx - 1].1 + 1 };
    let unit_start = claim_spanned_comment_start_line(lines, raw, comment_spans, s_line, floor);
    if idx > 0
      && has_jsonc_comment_in_line_range(lines, comment_spans, floor, unit_start.saturating_sub(1))
      && permutation_crosses_barrier(order, idx - 1)
    {
      return Vec::new();
    }

    let slot_start = lines.line_start(unit_start);
    let slot_end = lines.line_content_end(raw, e_line);
    let ls_prop = lines.line_start(s_line);
    if !raw[ls_prop..prop.prop_span.start()].bytes().all(|b| b == b' ' || b == b'\t') {
      return Vec::new();
    }
    let after_prop = &raw[prop.prop_span.end().min(slot_end)..slot_end];
    let trimmed = after_prop.trim_start_matches([' ', '\t']);
    let (has_comma, suffix) =
      trimmed.strip_prefix(',').map_or((false, trimmed), |rest| (true, rest));
    if !suffix.trim().is_empty() && !is_jsonc_inline_comment(suffix.trim()) {
      return Vec::new();
    }
    slots.push(ByteSpan::new(slot_start, slot_end));
    parts.push((raw[slot_start..prop.prop_span.end()].to_owned(), has_comma, suffix.to_owned()));
  }

  permute_comma_normalized_slots(ctx, &slots, &parts, order)
}

fn has_jsonc_comment_in_line_range(
  lines: &LineIndex,
  comment_spans: &[ByteSpan],
  start_line: usize,
  end_line: usize,
) -> bool {
  if start_line > end_line {
    return false;
  }
  comment_spans.iter().any(|sp| {
    let line = lines.line_at_offset(sp.start());
    line >= start_line && line <= end_line
  })
}

fn is_jsonc_inline_comment(trimmed: &str) -> bool {
  trimmed.starts_with("//")
    || (trimmed.starts_with("/*")
      && trimmed.ends_with("*/")
      && trimmed.len() >= 4
      && !trimmed[2..trimmed.len() - 2].contains("*/"))
}

#[cfg(test)]
#[path = "config_fix_test.rs"]
mod tests;
