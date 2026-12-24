//! Deterministic `config-sorted` rules for `tarski.toml` and `project.toml` manifests.

use super::super::config_fix::{
  TomlTableBlock,
  build_toml_inline_table_sort_edits,
  build_toml_section_key_sort_edits,
  build_toml_string_array_edits,
  build_toml_table_array_edits,
  emit_pending_violations,
};
use crate::config::line_number_at_offset;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError, TextEdit};
use crate::rules::text_fix::{LineIndex, PendingViolation, SourceLineContext};
use crate::toml_scan::{
  ScannedArrayTables,
  ScannedSection,
  ScannedSectionKey,
  find_toml_key_array_span,
  find_toml_key_inline_table_span,
  scan_toml_inline_table_entries,
  scan_toml_sections_list,
  scan_toml_single_section_ranges,
  scan_toml_table_array_blocks,
};

pub(super) fn check_tarski_toml(
  path: &RepoPath,
  raw: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let lines = LineIndex::new(raw);
  let context = SourceLineContext { path, source: raw, lines: &lines };
  check_tarski_naming_sorting(&context, &parsed, diagnostics);

  let Some(array) = parsed.get("thresholds").and_then(toml::Value::as_array) else {
    return Ok(());
  };

  let tables = scan_toml_table_array_blocks(raw, &lines);
  let scanned = tables.by_name.get("thresholds").map_or(&[][..], Vec::as_slice);
  let mut blocks = Vec::new();
  let mut can_fix_blocks = scanned.len() == array.len();
  let mut previous_file: Option<&str> = None;
  let mut block_violations: Vec<PendingViolation> = Vec::new();

  for (index, entry) in array.iter().enumerate() {
    let Some(file_value) = entry.get("file").and_then(toml::Value::as_str) else {
      can_fix_blocks = false;
      continue;
    };
    let block_option = scanned.get(index);
    let line = block_option.map_or_else(|| find_literal_line(raw, file_value), |b| b.header_line);
    let span = block_option.map(|b| b.header_span);
    if let Some(previous) = previous_file
      && file_value < previous
    {
      block_violations.push(PendingViolation {
        line,
        span,
        message: format!(
          "Unsorted `[[thresholds]]` entry '{file_value}' after '{previous}'; sort `[[thresholds]]` entries alphabetically by `file`."
        ),
      });
    } else {
      previous_file = Some(file_value);
    }

    if let Some(b) = block_option {
      blocks.push(TomlTableBlock {
        sort_key: file_value.to_owned(),
        header_line: b.header_line,
        body_end_line: b.body_end_line,
      });
    }

    if let Some(keys_array) = entry.get("keys").and_then(toml::Value::as_array) {
      let label = format!("[[thresholds]] ({file_value}) keys");
      let array_span = block_option.and_then(|b| {
        find_toml_key_array_span(raw, &lines, (b.header_line, b.body_end_line), "keys")
      });
      check_toml_string_array_sorted(&context, keys_array, array_span, &label, diagnostics);
    }
  }

  if !block_violations.is_empty() {
    let edits = if can_fix_blocks {
      build_toml_table_array_edits(&context, &blocks, &tables.all_header_lines)
    } else {
      Vec::new()
    };
    emit_pending_violations(path, block_violations, &edits, diagnostics);
  }
  Ok(())
}

pub(super) fn check_project_toml(
  path: &RepoPath,
  raw: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let lines = LineIndex::new(raw);
  let context = SourceLineContext { path, source: raw, lines: &lines };
  let tables = scan_toml_table_array_blocks(raw, &lines);
  let sections = scan_toml_sections_list(raw, &lines);

  check_project_naming_scoped_sorting(&context, &parsed, &tables, &sections, diagnostics);
  check_project_contracts_sorting(&context, &parsed, &tables, &sections, diagnostics);
  check_project_topology_sorting(&context, &parsed, diagnostics);
  Ok(())
}

pub(super) fn find_literal_line(raw: &str, needle: &str) -> usize {
  let quoted = format!("\"{needle}\"");
  raw
    .find(&quoted)
    .or_else(|| raw.find(needle))
    .map_or(1, |offset| line_number_at_offset(raw, offset))
}

fn check_tarski_naming_sorting(
  context: &SourceLineContext<'_>,
  parsed: &toml::Value,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(naming) = parsed.get("naming").and_then(toml::Value::as_table) else {
    return;
  };
  let section_ranges = scan_toml_single_section_ranges(context.source, context.lines);
  for array_key in ["allowed_compounds", "allowed_directories"] {
    if let Some(entries) = naming.get(array_key).and_then(toml::Value::as_array) {
      let array_span = section_ranges.get("naming").and_then(|&(start, end)| {
        find_toml_key_array_span(context.source, context.lines, (start, end), array_key)
      });
      let label = format!("[naming].{array_key}");
      check_toml_string_array_sorted(context, entries, array_span, &label, diagnostics);
    }
  }
  if let Some(banned) = naming.get("banned_subwords").and_then(toml::Value::as_table) {
    let sections = scan_toml_sections_list(context.source, context.lines);
    if let Some(section) = sections.iter().find(|item| item.name == "naming.banned_subwords") {
      check_banned_subwords_section(
        context,
        section,
        banned,
        "[naming.banned_subwords]",
        diagnostics,
      );
    } else if let Some(&(start, end)) = section_ranges.get("naming")
      && let Some(inline_span) = find_toml_key_inline_table_span(
        context.source,
        context.lines,
        (start, end),
        "banned_subwords",
      )
    {
      check_toml_inline_table_sorted(
        context,
        inline_span,
        banned,
        "[naming].banned_subwords",
        diagnostics,
      );
    }
  }
}

fn check_project_naming_scoped_sorting(
  context: &SourceLineContext<'_>,
  parsed: &toml::Value,
  tables: &ScannedArrayTables,
  sections: &[ScannedSection],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(scoped) =
    parsed.get("naming").and_then(|table| table.get("scoped")).and_then(toml::Value::as_array)
  else {
    return;
  };
  let scanned = tables.by_name.get("naming.scoped").map_or(&[][..], Vec::as_slice);
  for (i, item) in scoped.iter().enumerate() {
    let Some(table) = item.as_table() else {
      continue;
    };
    let block = scanned.get(i);
    let range = block.map(|entry| (entry.header_line, entry.body_end_line));
    for array_key in ["exclude_paths", "paths"] {
      if let Some(array) = table.get(array_key).and_then(toml::Value::as_array) {
        let array_span = range.and_then(|line_range| {
          find_toml_key_array_span(context.source, context.lines, line_range, array_key)
        });
        let label = format!("[[naming.scoped]] ({i}) {array_key}");
        check_toml_string_array_sorted(context, array, array_span, &label, diagnostics);
      }
    }
    if let Some(banned) = table.get("banned_subwords").and_then(toml::Value::as_table)
      && let Some(entry) = block
    {
      let line_range = (entry.header_line, entry.body_end_line);
      let label = format!("[[naming.scoped]] ({i}) banned_subwords");
      if let Some(inline_span) = find_toml_key_inline_table_span(
        context.source,
        context.lines,
        line_range,
        "banned_subwords",
      ) {
        check_toml_inline_table_sorted(context, inline_span, banned, &label, diagnostics);
      } else if let Some(sub_table) =
        tables.find_attached_sub_table(sections, entry.header_line, "naming.scoped.banned_subwords")
      {
        check_banned_subwords_section(context, sub_table, banned, &label, diagnostics);
      }
    }
  }
}

fn check_project_contracts_sorting(
  context: &SourceLineContext<'_>,
  parsed: &toml::Value,
  tables: &ScannedArrayTables,
  sections: &[ScannedSection],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(contracts) = parsed.get("contracts").and_then(toml::Value::as_array) else {
    return;
  };
  let scanned = tables.by_name.get("contracts").map_or(&[][..], Vec::as_slice);
  for (i, item) in contracts.iter().enumerate() {
    let Some(table) = item.as_table() else {
      continue;
    };
    let block = scanned.get(i);
    let range = block.map(|entry| (entry.header_line, entry.body_end_line));
    for array_key in ["constants", "sources", "types"] {
      if let Some(array) = table.get(array_key).and_then(toml::Value::as_array) {
        let array_span = range.and_then(|line_range| {
          find_toml_key_array_span(context.source, context.lines, line_range, array_key)
        });
        let label = format!("[[contracts]] ({i}) {array_key}");
        check_toml_string_array_sorted(context, array, array_span, &label, diagnostics);
      }
    }
    if let Some(manifest_constants) =
      table.get("manifest_constants").and_then(toml::Value::as_table)
      && let Some(entry) = block
    {
      let line_range = (entry.header_line, entry.body_end_line);
      let label = format!("[[contracts]] ({i}) manifest_constants");
      if let Some(inline_span) = find_toml_key_inline_table_span(
        context.source,
        context.lines,
        line_range,
        "manifest_constants",
      ) {
        check_toml_inline_table_sorted(
          context,
          inline_span,
          manifest_constants,
          &label,
          diagnostics,
        );
      } else if let Some(sub_table) =
        tables.find_attached_sub_table(sections, entry.header_line, "contracts.manifest_constants")
      {
        check_toml_section_keys_sorted(
          context,
          sub_table.header_line,
          &sub_table.keys,
          &label,
          diagnostics,
        );
      }
    }
  }
}

fn check_project_topology_sorting(
  context: &SourceLineContext<'_>,
  parsed: &toml::Value,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(topology) = parsed.get("topology").and_then(toml::Value::as_table) else {
    return;
  };
  let section_ranges = scan_toml_single_section_ranges(context.source, context.lines);

  for (key, value) in topology {
    if let Some(array) = value.as_array() {
      let label = format!("[topology].{key}");
      let array_span = section_ranges.get("topology").and_then(|&(start, end)| {
        find_toml_key_array_span(context.source, context.lines, (start, end), key)
      });
      check_toml_string_array_sorted(context, array, array_span, &label, diagnostics);
    } else if let Some(sub_table) = value.as_table() {
      let sub_section = format!("topology.{key}");
      for (sub_key, sub_value) in sub_table {
        if let Some(array) = sub_value.as_array() {
          let label = format!("[topology.{key}].{sub_key}");
          let array_span = section_ranges.get(&sub_section).and_then(|&(start, end)| {
            find_toml_key_array_span(context.source, context.lines, (start, end), sub_key)
          });
          check_toml_string_array_sorted(context, array, array_span, &label, diagnostics);
        }
      }
    }
  }
}

fn check_banned_subwords_section(
  context: &SourceLineContext<'_>,
  section: &ScannedSection,
  parsed_banned: &toml::map::Map<String, toml::Value>,
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_toml_section_keys_sorted(context, section.header_line, &section.keys, label, diagnostics);
  for entry in &section.keys {
    if let Some(hint_array) = parsed_banned.get(&entry.key).and_then(toml::Value::as_array) {
      let array_span = find_toml_key_array_span(
        context.source,
        context.lines,
        (entry.start_line, entry.end_line),
        &entry.key,
      );
      let entry_label = format!("{label}.{}", entry.key);
      check_toml_string_array_sorted(context, hint_array, array_span, &entry_label, diagnostics);
    }
  }
}

fn check_toml_section_keys_sorted(
  context: &SourceLineContext<'_>,
  header_line: usize,
  ordered: &[ScannedSectionKey],
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut previous: Option<(&str, usize)> = None;
  let mut violations = Vec::new();
  for entry in ordered {
    if let Some((previous_key, previous_line)) = previous
      && entry.key.as_str().cmp(previous_key).is_lt()
    {
      violations.push(PendingViolation {
        line: entry.start_line,
        span: Some(entry.key_span),
        message: format!(
          "Unsorted key '{}' after '{previous_key}' (line {previous_line}) in `{label}`; sort keys alphabetically.",
          entry.key
        ),
      });
    } else {
      previous = Some((entry.key.as_str(), entry.start_line));
    }
  }
  if !violations.is_empty() {
    let edits = build_toml_section_key_sort_edits(context, header_line, ordered);
    emit_pending_violations(context.path, violations, &edits, diagnostics);
  }
}

fn check_toml_inline_table_sorted(
  context: &SourceLineContext<'_>,
  table_span: ByteSpan,
  parsed_table: &toml::map::Map<String, toml::Value>,
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let entries = scan_toml_inline_table_entries(context.source, table_span);
  let mut previous: Option<&str> = None;
  let mut violations = Vec::new();
  for entry in &entries {
    if let Some(previous_key) = previous
      && entry.key.as_str().cmp(previous_key).is_lt()
    {
      violations.push(PendingViolation {
        line: line_number_at_offset(context.source, entry.key_span.start()),
        span: Some(entry.key_span),
        message: format!(
          "Unsorted key '{}' after '{previous_key}' in `{label}`; sort inline table keys alphabetically.",
          entry.key
        ),
      });
    } else {
      previous = Some(entry.key.as_str());
    }
    if let Some(hint_array) = parsed_table.get(&entry.key).and_then(toml::Value::as_array) {
      let array_label = format!("{label}.{}", entry.key);
      check_toml_string_array_sorted(
        context,
        hint_array,
        Some(entry.value_span),
        &array_label,
        diagnostics,
      );
    }
  }
  if !violations.is_empty() {
    let edits = build_toml_inline_table_sort_edits(context, table_span, &entries);
    emit_pending_violations(context.path, violations, &edits, diagnostics);
  }
}

fn check_toml_string_array_sorted(
  context: &SourceLineContext<'_>,
  array: &[toml::Value],
  array_span: Option<ByteSpan>,
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let decoded: Vec<&str> = array.iter().filter_map(toml::Value::as_str).collect();
  if decoded.len() != array.len() {
    return;
  }
  let mut previous: Option<&str> = None;
  let mut violations: Vec<PendingViolation> = Vec::new();
  for &item in &decoded {
    if let Some(previous_item) = previous
      && item < previous_item
    {
      let (line, span) = find_literal_in_optional_span(context.source, item, array_span);
      violations.push(PendingViolation {
        line,
        span,
        message: format!(
          "Unsorted entry '{item}' after '{previous_item}' in `{label}`; sort string array entries alphabetically."
        ),
      });
    } else {
      previous = Some(item);
    }
  }
  if violations.is_empty() {
    return;
  }
  let edits: Vec<TextEdit> =
    array_span.map_or_else(Vec::new, |span| build_toml_string_array_edits(context, span, &decoded));
  emit_pending_violations(context.path, violations, &edits, diagnostics);
}

fn find_literal_in_optional_span(
  raw: &str,
  needle: &str,
  scope: Option<ByteSpan>,
) -> (usize, Option<ByteSpan>) {
  let quoted = format!("\"{needle}\"");
  if let Some(span) = scope
    && let Some(relative_offset) = raw[span.start()..span.end()].find(&quoted)
  {
    let start = span.start() + relative_offset;
    let end = start + quoted.len();
    return (line_number_at_offset(raw, start), Some(ByteSpan::new(start, end)));
  }
  (find_literal_line(raw, needle), None)
}
