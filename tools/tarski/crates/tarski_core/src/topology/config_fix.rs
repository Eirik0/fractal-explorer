//! Deterministic `TextEdit` builders and shared JSONC AST helpers for `config-sorted` across
//! Cargo lint tables, `.clippy.toml`, `.cspell.json`, `.oxlintrc.json`, `tarski.toml`, and
//! `project.toml`.

use std::collections::BTreeMap;

use oxc_allocator::Allocator;
use oxc_ast::Comment;
use oxc_ast::ast::{
  ArrayExpression,
  Expression,
  ObjectExpression,
  ObjectPropertyKind,
  PropertyKey,
  Statement,
};
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};

use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, LintError, RepoPath, TextEdit};
use crate::rules::text_fix::{
  LineIndex,
  PendingViolation,
  SourceLineCtx,
  claim_attached_comment_start_line,
  claim_spanned_comment_start_line,
  detect_newline,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_comma_normalized_slots,
  permute_slots,
};
use crate::toml_scan::{is_toml_comment_line, scan_toml_array_string_tokens};

pub(super) const RULE_CONFIG_SORTED: &str = "config-sorted";
const JSONC_WRAP_PREFIX: &str = "const _cfg = ";

pub(super) struct CargoLintEntry {
  pub(super) key: String,
  pub(super) start_line: usize,
  pub(super) end_line: usize,
  pub(super) band: u8,
}

pub(super) struct JsoncSortableItem {
  pub(super) sort_key: String,
  pub(super) span: ByteSpan,
}

pub(super) struct TomlTableBlock {
  pub(super) sort_key: String,
  pub(super) header_line: usize,
  pub(super) body_end_line: usize,
}

pub(super) fn with_parsed_jsonc_root_object<F>(
  rel: &RepoPath,
  raw: &str,
  inspect: F,
) -> Result<(), LintError>
where
  F: FnOnce(&SourceLineCtx<'_>, &ObjectExpression<'_>, &[ByteSpan]) -> Result<(), LintError>,
{
  let wrapped = format!("{JSONC_WRAP_PREFIX}{raw}\n;");
  let allocator = Allocator::default();
  let parsed = OxcParser::new(&allocator, &wrapped, SourceType::ts()).parse();
  if let Some(err) = parsed.diagnostics.first() {
    return Err(LintError::Parse { path: rel.clone(), message: err.to_string() });
  }
  if parsed.program.body.len() != 1 {
    return Err(LintError::Parse {
      path: rel.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  }
  let Some(Statement::VariableDeclaration(var_decl)) = parsed.program.body.first() else {
    return Err(LintError::Parse {
      path: rel.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  };
  if var_decl.declarations.len() != 1 {
    return Err(LintError::Parse {
      path: rel.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  }
  let Some(Expression::ObjectExpression(root_obj)) =
    var_decl.declarations.first().and_then(|decl| decl.init.as_ref())
  else {
    return Err(LintError::Parse {
      path: rel.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  };

  let lines = LineIndex::new(raw);
  let ctx = SourceLineCtx { rel, source: raw, lines: &lines };
  let comments = shift_jsonc_comments(raw, &parsed.program.comments);
  inspect(&ctx, root_obj, &comments)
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

pub(super) fn check_jsonc_string_array_sorted(
  ctx: &SourceLineCtx<'_>,
  comments: &[ByteSpan],
  array_expr: &ArrayExpression<'_>,
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(array_span) = shift_oxc_span(ctx.source, array_expr.span) else {
    return;
  };
  let mut items = Vec::with_capacity(array_expr.elements.len());
  let mut can_fix = true;
  let mut has_duplicate = false;
  let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
  let mut prev: Option<(&str, usize)> = None;
  let mut violations = Vec::new();

  for member in &array_expr.elements {
    let Some(Expression::StringLiteral(lit)) = member.as_expression() else {
      can_fix = false;
      continue;
    };
    let Some(span) = shift_oxc_span(ctx.source, lit.span) else {
      can_fix = false;
      continue;
    };
    let Some(raw_val) = lit.value.as_str() else {
      can_fix = false;
      continue;
    };
    let line = line_number_at_offset(ctx.source, span.start());
    if let Some(&first_line) = seen.get(raw_val) {
      has_duplicate = true;
      violations.push(PendingViolation {
        line,
        span: Some(span),
        message: format!("Duplicate entry '{raw_val}' after line {first_line} in `{label}`."),
      });
    } else {
      seen.insert(raw_val, line);
      if let Some((prev_val, prev_line)) = prev {
        if raw_val < prev_val {
          violations.push(PendingViolation {
            line,
            span: Some(span),
            message: format!(
              "Unsorted entry '{raw_val}' after '{prev_val}' (line {prev_line}) in `{label}`; sort string array entries alphabetically."
            ),
          });
        } else {
          prev = Some((raw_val, line));
        }
      } else {
        prev = Some((raw_val, line));
      }
    }
    items.push(JsoncSortableItem { sort_key: raw_val.to_owned(), span });
  }

  if violations.is_empty() {
    return;
  }
  let edits = if can_fix && !has_duplicate {
    build_jsonc_container_sort_edits(ctx, array_span, &items, comments)
  } else {
    Vec::new()
  };
  emit_pending_violations(ctx.rel, violations, &edits, diagnostics);
}

pub(super) fn build_jsonc_container_sort_edits(
  ctx: &SourceLineCtx<'_>,
  container_span: ByteSpan,
  items: &[JsoncSortableItem],
  comment_spans: &[ByteSpan],
) -> Vec<TextEdit> {
  if items.len() < 2 {
    return Vec::new();
  }
  let raw = ctx.source;
  let mut order: Vec<usize> = (0..items.len()).collect();
  order.sort_by(|&a, &b| items[a].sort_key.cmp(&items[b].sort_key));

  let open_line = ctx.lines.line_at_offset(container_span.start());
  let close_line =
    ctx.lines.line_at_offset(container_span.end().saturating_sub(1).max(container_span.start()));

  if open_line == close_line {
    if has_intersecting_comment(container_span, comment_spans) {
      return Vec::new();
    }
    let slots: Vec<ByteSpan> = items.iter().map(|item| item.span).collect();
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&orig| raw[items[orig].span.start()..items[orig].span.end()].to_owned())
      .collect();
    return permute_slots(ctx.rel, raw, &slots, &sorted_texts);
  }

  let spans: Vec<ByteSpan> = items.iter().map(|item| item.span).collect();
  permute_multiline_jsonc_spans(ctx, (open_line, close_line), &spans, comment_spans, &order)
}

pub(super) fn emit_pending_violations(
  rel: &RepoPath,
  violations: Vec<PendingViolation>,
  edits: &[TextEdit],
  diagnostics: &mut Vec<Diagnostic>,
) {
  for violation in violations {
    let mut diagnostic =
      Diagnostic::error(rel, violation.line, RULE_CONFIG_SORTED, violation.message)
        .with_edits(edits.to_vec());
    if let Some(span) = violation.span {
      diagnostic = diagnostic.with_span(span);
    }
    diagnostics.push(diagnostic);
  }
}

pub(super) fn find_object_prop<'a, 'b>(
  obj: &'b ObjectExpression<'a>,
  target: &str,
) -> Option<&'b Expression<'a>> {
  find_object_prop_with_key_span(obj, target).map(|(_, value)| value)
}

pub(super) fn find_object_prop_with_key_span<'a, 'b>(
  obj: &'b ObjectExpression<'a>,
  target: &str,
) -> Option<(oxc_span::Span, &'b Expression<'a>)> {
  for prop_kind in &obj.properties {
    if let ObjectPropertyKind::ObjectProperty(prop) = prop_kind
      && extract_prop_key_name(&prop.key).as_deref() == Some(target)
    {
      return Some((prop.key.span(), &prop.value));
    }
  }
  None
}

pub(super) fn extract_prop_key_name(key: &PropertyKey<'_>) -> Option<String> {
  key
    .static_name()
    .and_then(oxc_ast::StaticPropertyName::into_cow_str)
    .map(std::borrow::Cow::into_owned)
}

pub(super) fn line_at_oxc_span(raw: &str, span: oxc_span::Span) -> (usize, Option<ByteSpan>) {
  shift_oxc_span(raw, span)
    .map_or((1, None), |shifted| (line_number_at_offset(raw, shifted.start()), Some(shifted)))
}

pub(super) fn shift_oxc_span(raw: &str, span: oxc_span::Span) -> Option<ByteSpan> {
  let prefix_len = u32::try_from(JSONC_WRAP_PREFIX.len()).ok()?;
  let start = usize::try_from(span.start.checked_sub(prefix_len)?).ok()?;
  let end = usize::try_from(span.end.checked_sub(prefix_len)?).ok()?;
  if start <= end && end <= raw.len() && raw.is_char_boundary(start) && raw.is_char_boundary(end) {
    Some(ByteSpan::new(start, end))
  } else {
    None
  }
}

fn shift_jsonc_comments(raw: &str, comments: &[Comment]) -> Vec<ByteSpan> {
  comments.iter().filter_map(|comment| shift_oxc_span(raw, comment.span)).collect()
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
    let (has_comma, suffix) = trimmed.strip_prefix(',').map_or_else(
      || (false, if trimmed.is_empty() { "" } else { after_tok }),
      |rest| (true, rest),
    );
    if !suffix.trim().is_empty() && !is_toml_comment_line(suffix) {
      return Vec::new();
    }
    slots.push(ByteSpan::new(slot_start, slot_end));
    parts.push((raw[slot_start..sp.end()].to_owned(), has_comma, suffix.to_owned()));
  }

  permute_comma_normalized_slots(ctx, &slots, &parts, order)
}

fn permute_multiline_jsonc_spans(
  ctx: &SourceLineCtx<'_>,
  delimiter_lines: (usize, usize),
  item_spans: &[ByteSpan],
  comment_spans: &[ByteSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let (open_line, close_line) = delimiter_lines;
  let raw = ctx.source;
  let lines = ctx.lines;
  let item_lines: Vec<(usize, usize)> = item_spans
    .iter()
    .map(|span| {
      let end_last = span.end().saturating_sub(1).max(span.start());
      (lines.line_at_offset(span.start()), lines.line_at_offset(end_last))
    })
    .collect();
  if item_lines[0].0 <= open_line
    || item_lines[item_lines.len() - 1].1 >= close_line
    || item_lines.windows(2).any(|w| w[0].1 >= w[1].0)
  {
    return Vec::new();
  }

  let mut slots = Vec::with_capacity(item_spans.len());
  let mut parts = Vec::with_capacity(item_spans.len());
  for (i, item_span) in item_spans.iter().enumerate() {
    let (s_line, e_line) = item_lines[i];
    let floor = if i == 0 { open_line + 1 } else { item_lines[i - 1].1 + 1 };
    let unit_start = claim_spanned_comment_start_line(lines, raw, comment_spans, s_line, floor);
    if i > 0
      && has_jsonc_comment_in_line_range(lines, comment_spans, floor, unit_start.saturating_sub(1))
      && permutation_crosses_barrier(order, i - 1)
    {
      return Vec::new();
    }

    let slot_start = lines.line_start(unit_start);
    let slot_end = lines.line_content_end(raw, e_line);
    let ls_item = lines.line_start(s_line);
    if !raw[ls_item..item_span.start()].bytes().all(|b| b == b' ' || b == b'\t') {
      return Vec::new();
    }
    let after_item = &raw[item_span.end().min(slot_end)..slot_end];
    let trimmed = after_item.trim_start_matches([' ', '\t']);
    let (has_comma, suffix) = trimmed.strip_prefix(',').map_or_else(
      || (false, if trimmed.is_empty() { "" } else { after_item }),
      |rest| (true, rest),
    );
    if !suffix.trim().is_empty() && !is_jsonc_inline_comment(suffix.trim()) {
      return Vec::new();
    }
    slots.push(ByteSpan::new(slot_start, slot_end));
    parts.push((raw[slot_start..item_span.end()].to_owned(), has_comma, suffix.to_owned()));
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

fn has_intersecting_comment(span: ByteSpan, comment_spans: &[ByteSpan]) -> bool {
  comment_spans.iter().any(|comment| comment.start() < span.end() && comment.end() > span.start())
}

#[cfg(test)]
#[path = "config_fix_test.rs"]
mod tests;
