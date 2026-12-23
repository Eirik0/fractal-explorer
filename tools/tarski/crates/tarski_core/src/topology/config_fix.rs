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
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError, TextEdit};
use crate::rules::text_fix::{
  LineIndex,
  PendingViolation,
  SourceLineContext,
  claim_attached_comment_start_line,
  claim_spanned_comment_start_line,
  detect_newline,
  gap_has_unattached_comment,
  permutation_crosses_barrier,
  permute_comma_normalized_slots,
  permute_slots,
};
use crate::toml_scan::{
  ScannedInlineTableEntry,
  ScannedSectionKey,
  is_toml_comment_line,
  scan_toml_array_string_tokens,
};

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
  path: &RepoPath,
  raw: &str,
  inspect: F,
) -> Result<(), TarskiError>
where
  F: FnOnce(&SourceLineContext<'_>, &ObjectExpression<'_>, &[ByteSpan]) -> Result<(), TarskiError>,
{
  let wrapped = format!("{JSONC_WRAP_PREFIX}{raw}\n;");
  let allocator = Allocator::default();
  let parsed = OxcParser::new(&allocator, &wrapped, SourceType::ts()).parse();
  if let Some(error) = parsed.diagnostics.first() {
    return Err(TarskiError::Parse { path: path.clone(), message: error.to_string() });
  }
  if parsed.program.body.len() != 1 {
    return Err(TarskiError::Parse {
      path: path.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  }
  let Some(Statement::VariableDeclaration(var_declaration)) = parsed.program.body.first() else {
    return Err(TarskiError::Parse {
      path: path.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  };
  if var_declaration.declarations.len() != 1 {
    return Err(TarskiError::Parse {
      path: path.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  }
  let Some(Expression::ObjectExpression(root_object)) =
    var_declaration.declarations.first().and_then(|declaration| declaration.init.as_ref())
  else {
    return Err(TarskiError::Parse {
      path: path.clone(),
      message: "expected a single root JSONC object".to_owned(),
    });
  };

  let lines = LineIndex::new(raw);
  let context = SourceLineContext { path, source: raw, lines: &lines };
  let comments = shift_jsonc_comments(raw, &parsed.program.comments);
  inspect(&context, root_object, &comments)
}

pub(super) fn build_cargo_section_edits(
  context: &SourceLineContext<'_>,
  header_line: usize,
  entries: &[CargoLintEntry],
) -> Vec<TextEdit> {
  if entries.len() < 2 {
    return Vec::new();
  }
  let raw = context.source;
  let mut order: Vec<usize> = (0..entries.len()).collect();
  order.sort_by(|&a, &b| {
    (entries[a].band, entries[a].key.as_str()).cmp(&(entries[b].band, entries[b].key.as_str()))
  });

  let line_ranges: Vec<(usize, usize)> =
    entries.iter().map(|entry| (entry.start_line, entry.end_line)).collect();
  let Some((slots, has_any_unattached_comment)) =
    collect_toml_section_slots(context, header_line, &line_ranges, &order)
  else {
    return Vec::new();
  };

  if has_any_unattached_comment {
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&original| raw[slots[original].start()..slots[original].end()].to_owned())
      .collect();
    return permute_slots(context.path, raw, &slots, &sorted_texts);
  }

  let newline = detect_newline(raw);
  let mut band0 = Vec::new();
  let mut band1 = Vec::new();
  for &original in &order {
    let slice = &raw[slots[original].start()..slots[original].end()];
    if entries[original].band == 0 {
      band0.push(slice);
    } else {
      band1.push(slice);
    }
  }
  let replacement = match (band0.is_empty(), band1.is_empty()) {
    (false, false) => format!("{}{newline}{newline}{}", band0.join(newline), band1.join(newline)),
    (false, true) => band0.join(newline),
    (true, _) => band1.join(newline),
  };

  let full_start = slots[0].start();
  let full_end = slots[slots.len() - 1].end();
  if raw[full_start..full_end] == replacement {
    return Vec::new();
  }
  vec![TextEdit::new(context.path, full_start, full_end, replacement)]
}

pub(super) fn build_toml_section_key_sort_edits(
  context: &SourceLineContext<'_>,
  header_line: usize,
  entries: &[ScannedSectionKey],
) -> Vec<TextEdit> {
  if entries.len() < 2 {
    return Vec::new();
  }
  let raw = context.source;
  let mut order: Vec<usize> = (0..entries.len()).collect();
  order.sort_by(|&a, &b| entries[a].key.cmp(&entries[b].key));

  let line_ranges: Vec<(usize, usize)> =
    entries.iter().map(|entry| (entry.start_line, entry.end_line)).collect();
  let Some((slots, _)) = collect_toml_section_slots(context, header_line, &line_ranges, &order)
  else {
    return Vec::new();
  };

  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&original| raw[slots[original].start()..slots[original].end()].to_owned())
    .collect();
  permute_slots(context.path, raw, &slots, &sorted_texts)
}

pub(super) fn build_toml_inline_table_sort_edits(
  context: &SourceLineContext<'_>,
  table_span: ByteSpan,
  entries: &[ScannedInlineTableEntry],
) -> Vec<TextEdit> {
  if entries.len() < 2 || context.source[table_span.start()..table_span.end()].contains('#') {
    return Vec::new();
  }
  let open_line = context.lines.line_at_offset(table_span.start());
  let close_line =
    context.lines.line_at_offset(table_span.end().saturating_sub(1).max(table_span.start()));
  if open_line != close_line {
    return Vec::new();
  }
  let mut order: Vec<usize> = (0..entries.len()).collect();
  order.sort_by(|&a, &b| entries[a].key.cmp(&entries[b].key));
  let slots: Vec<ByteSpan> = entries.iter().map(|entry| entry.entry_span).collect();
  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&original| {
      let span = entries[original].entry_span;
      context.source[span.start()..span.end()].to_owned()
    })
    .collect();
  permute_slots(context.path, context.source, &slots, &sorted_texts)
}

pub(super) fn build_toml_table_array_edits(
  context: &SourceLineContext<'_>,
  blocks: &[TomlTableBlock],
  all_header_lines: &[usize],
) -> Vec<TextEdit> {
  if blocks.len() < 2 {
    return Vec::new();
  }
  let raw = context.source;
  let lines = context.lines;
  let mut order: Vec<usize> = (0..blocks.len()).collect();
  order.sort_by(|&a, &b| blocks[a].sort_key.cmp(&blocks[b].sort_key));

  let mut slots = Vec::with_capacity(blocks.len());
  for (index, block) in blocks.iter().enumerate() {
    let previous_header_end = all_header_lines
      .iter()
      .copied()
      .filter(|&header_line| header_line < block.header_line)
      .max()
      .map_or(1, |header_line| header_line + 1);
    let previous_same_end = if index == 0 { 1 } else { blocks[index - 1].body_end_line + 1 };
    let floor = previous_header_end.max(previous_same_end);
    let unit_start =
      claim_attached_comment_start_line(lines, raw, block.header_line, floor, is_toml_comment_line);

    if index > 0 {
      let adjacent_in_file = !all_header_lines.iter().any(|&header_line| {
        header_line > blocks[index - 1].header_line && header_line < block.header_line
      });
      if adjacent_in_file
        && gap_has_unattached_comment(
          lines,
          raw,
          blocks[index - 1].body_end_line + 1,
          unit_start.saturating_sub(1),
          is_toml_comment_line,
        )
        && permutation_crosses_barrier(&order, index - 1)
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
  let sorted_texts: Vec<String> = order
    .iter()
    .map(|&original| raw[slots[original].start()..slots[original].end()].to_owned())
    .collect();
  permute_slots(context.path, raw, &slots, &sorted_texts)
}

pub(super) fn build_toml_string_array_edits(
  context: &SourceLineContext<'_>,
  array_span: ByteSpan,
  decoded_items: &[&str],
) -> Vec<TextEdit> {
  if decoded_items.len() < 2 {
    return Vec::new();
  }
  let raw = context.source;
  let token_spans = scan_toml_array_string_tokens(raw, array_span);
  if token_spans.len() != decoded_items.len() {
    return Vec::new();
  }

  let mut order: Vec<usize> = (0..decoded_items.len()).collect();
  order.sort_by(|&a, &b| decoded_items[a].cmp(decoded_items[b]));

  let open_line = context.lines.line_at_offset(array_span.start());
  let close_line =
    context.lines.line_at_offset(array_span.end().saturating_sub(1).max(array_span.start()));

  if open_line == close_line {
    if raw[array_span.start()..array_span.end()].contains('#') {
      return Vec::new();
    }
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&index| raw[token_spans[index].start()..token_spans[index].end()].to_owned())
      .collect();
    return permute_slots(context.path, raw, &token_spans, &sorted_texts);
  }

  permute_multiline_toml_array(context, (open_line, close_line), &token_spans, &order)
}

pub(super) fn check_jsonc_string_array_sorted(
  context: &SourceLineContext<'_>,
  comments: &[ByteSpan],
  array_expression: &ArrayExpression<'_>,
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(array_span) = shift_oxc_span(context.source, array_expression.span) else {
    return;
  };
  let mut items = Vec::with_capacity(array_expression.elements.len());
  let mut can_fix = true;
  let mut has_duplicate = false;
  let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
  let mut previous: Option<(&str, usize)> = None;
  let mut violations = Vec::new();

  for member in &array_expression.elements {
    let Some(Expression::StringLiteral(literal)) = member.as_expression() else {
      can_fix = false;
      continue;
    };
    let Some(span) = shift_oxc_span(context.source, literal.span) else {
      can_fix = false;
      continue;
    };
    let Some(raw_value) = literal.value.as_str() else {
      can_fix = false;
      continue;
    };
    let line = line_number_at_offset(context.source, span.start());
    if let Some(&first_line) = seen.get(raw_value) {
      has_duplicate = true;
      violations.push(PendingViolation {
        line,
        span: Some(span),
        message: format!("Duplicate entry '{raw_value}' after line {first_line} in `{label}`."),
      });
    } else {
      seen.insert(raw_value, line);
      if let Some((previous_value, previous_line)) = previous {
        if raw_value < previous_value {
          violations.push(PendingViolation {
            line,
            span: Some(span),
            message: format!(
              "Unsorted entry '{raw_value}' after '{previous_value}' (line {previous_line}) in `{label}`; sort string array entries alphabetically."
            ),
          });
        } else {
          previous = Some((raw_value, line));
        }
      } else {
        previous = Some((raw_value, line));
      }
    }
    items.push(JsoncSortableItem { sort_key: raw_value.to_owned(), span });
  }

  if violations.is_empty() {
    return;
  }
  let edits = if can_fix && !has_duplicate {
    build_jsonc_container_sort_edits(context, array_span, &items, comments)
  } else {
    Vec::new()
  };
  emit_pending_violations(context.path, violations, &edits, diagnostics);
}

pub(super) fn build_jsonc_container_sort_edits(
  context: &SourceLineContext<'_>,
  container_span: ByteSpan,
  items: &[JsoncSortableItem],
  comment_spans: &[ByteSpan],
) -> Vec<TextEdit> {
  if items.len() < 2 {
    return Vec::new();
  }
  let raw = context.source;
  let mut order: Vec<usize> = (0..items.len()).collect();
  order.sort_by(|&a, &b| items[a].sort_key.cmp(&items[b].sort_key));

  let open_line = context.lines.line_at_offset(container_span.start());
  let close_line = context
    .lines
    .line_at_offset(container_span.end().saturating_sub(1).max(container_span.start()));

  if open_line == close_line {
    if has_intersecting_comment(container_span, comment_spans) {
      return Vec::new();
    }
    let slots: Vec<ByteSpan> = items.iter().map(|item| item.span).collect();
    let sorted_texts: Vec<String> = order
      .iter()
      .map(|&original| raw[items[original].span.start()..items[original].span.end()].to_owned())
      .collect();
    return permute_slots(context.path, raw, &slots, &sorted_texts);
  }

  let spans: Vec<ByteSpan> = items.iter().map(|item| item.span).collect();
  permute_multiline_jsonc_spans(context, (open_line, close_line), &spans, comment_spans, &order)
}

pub(super) fn emit_pending_violations(
  path: &RepoPath,
  violations: Vec<PendingViolation>,
  edits: &[TextEdit],
  diagnostics: &mut Vec<Diagnostic>,
) {
  for violation in violations {
    let mut diagnostic =
      Diagnostic::error(path, violation.line, RULE_CONFIG_SORTED, violation.message)
        .with_edits(edits.to_vec());
    if let Some(span) = violation.span {
      diagnostic = diagnostic.with_span(span);
    }
    diagnostics.push(diagnostic);
  }
}

pub(super) fn check_jsonc_duplicate_keys(
  context: &SourceLineContext<'_>,
  root_object: &ObjectExpression<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_jsonc_object_duplicate_keys(context, root_object, diagnostics);
}

pub(super) fn find_object_property<'a, 'b>(
  object: &'b ObjectExpression<'a>,
  target: &str,
) -> Option<&'b Expression<'a>> {
  find_object_property_with_key_span(object, target).map(|(_, value)| value)
}

pub(super) fn find_object_property_with_key_span<'a, 'b>(
  object: &'b ObjectExpression<'a>,
  target: &str,
) -> Option<(oxc_span::Span, &'b Expression<'a>)> {
  for property_kind in object.properties.iter().rev() {
    if let ObjectPropertyKind::ObjectProperty(property) = property_kind
      && extract_property_key_name(&property.key).as_deref() == Some(target)
    {
      return Some((property.key.span(), &property.value));
    }
  }
  None
}

pub(super) fn extract_property_key_name(key: &PropertyKey<'_>) -> Option<String> {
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

fn collect_toml_section_slots(
  context: &SourceLineContext<'_>,
  header_line: usize,
  line_ranges: &[(usize, usize)],
  order: &[usize],
) -> Option<(Vec<ByteSpan>, bool)> {
  let raw = context.source;
  let lines = context.lines;
  let mut slots = Vec::with_capacity(line_ranges.len());
  let mut has_any_unattached_comment = false;

  for (i, &(start_line, end_line)) in line_ranges.iter().enumerate() {
    let floor = if i == 0 { header_line + 1 } else { line_ranges[i - 1].1 + 1 };
    let unit_start =
      claim_attached_comment_start_line(lines, raw, start_line, floor, is_toml_comment_line);
    if i > 0
      && gap_has_unattached_comment(
        lines,
        raw,
        floor,
        unit_start.saturating_sub(1),
        is_toml_comment_line,
      )
    {
      has_any_unattached_comment = true;
      if permutation_crosses_barrier(order, i - 1) {
        return None;
      }
    }
    slots.push(ByteSpan::new(lines.line_start(unit_start), lines.line_content_end(raw, end_line)));
  }
  Some((slots, has_any_unattached_comment))
}

fn check_jsonc_object_duplicate_keys(
  context: &SourceLineContext<'_>,
  object: &ObjectExpression<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut seen: BTreeMap<String, usize> = BTreeMap::new();
  for property_kind in &object.properties {
    let ObjectPropertyKind::ObjectProperty(property) = property_kind else {
      continue;
    };
    if let Some(key) = extract_property_key_name(&property.key) {
      let (line, span) = line_at_oxc_span(context.source, property.key.span());
      if let Some(&first_line) = seen.get(&key) {
        let mut diagnostic = Diagnostic::error(
          context.path,
          line,
          RULE_CONFIG_SORTED,
          format!(
            "Duplicate JSONC key '{key}' after line {first_line}; remove the duplicate property."
          ),
        );
        if let Some(key_span) = span {
          diagnostic = diagnostic.with_span(key_span);
        }
        diagnostics.push(diagnostic);
      } else {
        seen.insert(key, line);
      }
    }
    check_jsonc_expression_duplicate_keys(context, &property.value, diagnostics);
  }
}

fn check_jsonc_expression_duplicate_keys(
  context: &SourceLineContext<'_>,
  expression: &Expression<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  match expression {
    Expression::ObjectExpression(nested_object) => {
      check_jsonc_object_duplicate_keys(context, nested_object, diagnostics);
    }
    Expression::ArrayExpression(array_expression) => {
      for element in &array_expression.elements {
        if let Some(item_expression) = element.as_expression() {
          check_jsonc_expression_duplicate_keys(context, item_expression, diagnostics);
        }
      }
    }
    _ => {}
  }
}

fn permute_multiline_toml_array(
  context: &SourceLineContext<'_>,
  bracket_lines: (usize, usize),
  token_spans: &[ByteSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let (open_line, close_line) = bracket_lines;
  let raw = context.source;
  let lines = context.lines;
  let element_lines: Vec<(usize, usize)> = token_spans
    .iter()
    .map(|span| {
      let end_last = span.end().saturating_sub(1).max(span.start());
      (lines.line_at_offset(span.start()), lines.line_at_offset(end_last))
    })
    .collect();
  if element_lines[0].0 <= open_line
    || element_lines[element_lines.len() - 1].1 >= close_line
    || element_lines.windows(2).any(|w| w[0].1 >= w[1].0)
  {
    return Vec::new();
  }

  let mut slots = Vec::with_capacity(token_spans.len());
  let mut parts = Vec::with_capacity(token_spans.len());
  for (index, span) in token_spans.iter().enumerate() {
    let (s_line, e_line) = element_lines[index];
    let floor = if index == 0 { open_line + 1 } else { element_lines[index - 1].1 + 1 };
    let unit_start =
      claim_attached_comment_start_line(lines, raw, s_line, floor, is_toml_comment_line);
    if index > 0
      && gap_has_unattached_comment(
        lines,
        raw,
        floor,
        unit_start.saturating_sub(1),
        is_toml_comment_line,
      )
      && permutation_crosses_barrier(order, index - 1)
    {
      return Vec::new();
    }
    let slot_start = lines.line_start(unit_start);
    let slot_end = lines.line_content_end(raw, e_line);
    let after_token = &raw[span.end().min(slot_end)..slot_end];
    let trimmed = after_token.trim_start_matches([' ', '\t']);
    let (has_comma, suffix) = trimmed.strip_prefix(',').map_or_else(
      || (false, if trimmed.is_empty() { "" } else { after_token }),
      |rest| (true, rest),
    );
    if !suffix.trim().is_empty() && !is_toml_comment_line(suffix) {
      return Vec::new();
    }
    slots.push(ByteSpan::new(slot_start, slot_end));
    parts.push((raw[slot_start..span.end()].to_owned(), has_comma, suffix.to_owned()));
  }

  permute_comma_normalized_slots(context, &slots, &parts, order)
}

fn permute_multiline_jsonc_spans(
  context: &SourceLineContext<'_>,
  delimiter_lines: (usize, usize),
  item_spans: &[ByteSpan],
  comment_spans: &[ByteSpan],
  order: &[usize],
) -> Vec<TextEdit> {
  let (open_line, close_line) = delimiter_lines;
  let raw = context.source;
  let lines = context.lines;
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

  permute_comma_normalized_slots(context, &slots, &parts, order)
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
  comment_spans.iter().any(|span| {
    let line = lines.line_at_offset(span.start());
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
