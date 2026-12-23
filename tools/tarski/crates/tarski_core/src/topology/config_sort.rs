//! Deterministic `config-sorted` gate across Cargo lint tables, `.clippy.toml`, `.oxlintrc.json`,
//! `tarski.toml`, and `project.toml`.

use std::collections::BTreeSet;

use oxc_ast::ast::{Expression, ObjectExpression, ObjectPropertyKind};
use oxc_span::GetSpan;

use super::config_fix::{
  CargoLintEntry,
  JsoncSortableItem,
  TomlTableBlock,
  build_cargo_section_edits,
  build_jsonc_container_sort_edits,
  build_toml_inline_table_sort_edits,
  build_toml_section_key_sort_edits,
  build_toml_string_array_edits,
  build_toml_table_array_edits,
  check_jsonc_duplicate_keys,
  emit_pending_violations,
  extract_property_key_name,
  find_object_property,
  shift_oxc_span,
  with_parsed_jsonc_root_object,
};
use super::toolchain_parity::CLIPPY_CONFIG_NAME;
use crate::config::{DEFAULT_CONFIG_NAME, TarskiConfig, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError, TextEdit};
use crate::rules::text_fix::{LineIndex, PendingViolation, SourceLineContext};
use crate::toml_scan::{
  ScannedSection,
  find_toml_key_array_span,
  find_toml_key_inline_table_span,
  scan_toml_inline_table_entries,
  scan_toml_sections_detailed,
  scan_toml_sections_list,
  scan_toml_single_section_ranges,
  scan_toml_table_array_blocks,
};
use crate::vfs::RepoVfs;

pub(super) const CARGO_MANIFEST_NAME: &str = "Cargo.toml";
pub(super) const OXLINTRC_CONFIG_NAME: &str = ".oxlintrc.json";

pub(super) fn check_config_sorting(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  for path in vfs.files() {
    if path.as_str() == CARGO_MANIFEST_NAME || path.as_str().ends_with("/Cargo.toml") {
      let raw = vfs.read_utf8(path)?;
      check_cargo_lint_tables(path, raw, diagnostics)?;
    }
  }
  if let Some(path) = vfs.find_file(CLIPPY_CONFIG_NAME) {
    check_clippy_toml(path, vfs.read_utf8(path)?, diagnostics)?;
  }
  if let Some(path) = vfs.find_file(OXLINTRC_CONFIG_NAME) {
    check_oxlintrc_json(path, vfs.read_utf8(path)?, diagnostics)?;
  }
  if let Some(path) = vfs.find_file(DEFAULT_CONFIG_NAME) {
    check_tarski_toml(path, vfs.read_utf8(path)?, diagnostics)?;
  }
  let project_path = &config.general.project_manifest_path;
  if vfs.is_file(project_path) {
    check_project_toml_topology(project_path, vfs.read_utf8(project_path)?, diagnostics)?;
  }
  Ok(())
}

pub(super) fn check_config_sorting_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if path.as_str() == CARGO_MANIFEST_NAME || path.as_str().ends_with("/Cargo.toml") {
    check_cargo_lint_tables(path, vfs.read_utf8(path)?, diagnostics)?;
  } else if path.as_str() == CLIPPY_CONFIG_NAME {
    check_clippy_toml(path, vfs.read_utf8(path)?, diagnostics)?;
  } else if path.as_str() == OXLINTRC_CONFIG_NAME {
    check_oxlintrc_json(path, vfs.read_utf8(path)?, diagnostics)?;
  } else if path.as_str() == DEFAULT_CONFIG_NAME {
    check_tarski_toml(path, vfs.read_utf8(path)?, diagnostics)?;
  } else if path == &config.general.project_manifest_path {
    check_project_toml_topology(path, vfs.read_utf8(path)?, diagnostics)?;
  }
  Ok(())
}

fn check_cargo_lint_tables(
  path: &RepoPath,
  raw: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let lines = LineIndex::new(raw);
  let context = SourceLineContext { path, source: raw, lines: &lines };
  let section_keys = scan_toml_sections_detailed(raw, &lines);

  let sections = [
    ("lints.rust", parsed.get("lints").and_then(|l| l.get("rust"))),
    ("lints.clippy", parsed.get("lints").and_then(|l| l.get("clippy"))),
    (
      "workspace.lints.rust",
      parsed.get("workspace").and_then(|w| w.get("lints")).and_then(|l| l.get("rust")),
    ),
    (
      "workspace.lints.clippy",
      parsed.get("workspace").and_then(|w| w.get("lints")).and_then(|l| l.get("clippy")),
    ),
  ];

  for (header, option_value) in sections {
    let Some(table) = option_value.and_then(toml::Value::as_table) else {
      continue;
    };
    let Some((header_line, ordered)) = section_keys.get(header) else {
      continue;
    };
    let mut entries = Vec::with_capacity(ordered.len());
    let mut previous: Option<(u8, &str, usize)> = None;
    let mut violations: Vec<PendingViolation> = Vec::new();

    for item in ordered {
      let is_group = table
        .get(item.key.as_str())
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("priority"))
        .and_then(toml::Value::as_integer)
        == Some(-1);
      let band = u8::from(!is_group);
      if let Some((previous_band, previous_key, previous_line)) = previous
        && (band, item.key.as_str()) < (previous_band, previous_key)
      {
        let message = if band == 0 && previous_band == 1 {
          format!(
            "Lint group '{}' (`priority = -1`) in `[{header}]` must appear in the top group header band above individual lint '{previous_key}' (line {previous_line}).",
            item.key
          )
        } else {
          format!(
            "Unsorted lint '{}' after '{previous_key}' (line {previous_line}) in `[{header}]`; sort lint keys alphabetically within each priority band.",
            item.key
          )
        };
        violations.push(PendingViolation {
          line: item.start_line,
          span: Some(item.key_span),
          message,
        });
      } else {
        previous = Some((band, item.key.as_str(), item.start_line));
      }
      entries.push(CargoLintEntry {
        key: item.key.clone(),
        start_line: item.start_line,
        end_line: item.end_line,
        band,
      });
    }

    if !violations.is_empty() {
      let edits = build_cargo_section_edits(&context, *header_line, &entries);
      emit_pending_violations(path, violations, &edits, diagnostics);
    }
  }
  Ok(())
}

fn check_clippy_toml(
  path: &RepoPath,
  raw: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let Some(table) = parsed.as_table() else {
    return Ok(());
  };
  let lines = LineIndex::new(raw);
  let context = SourceLineContext { path, source: raw, lines: &lines };
  let tables = scan_toml_table_array_blocks(raw, &lines);

  for (key, value) in table {
    if key.starts_with("disallowed-")
      && let Some(array) = value.as_array()
    {
      let scanned = tables.by_name.get(key.as_str()).map_or(&[][..], Vec::as_slice);
      let mut blocks = Vec::new();
      let mut can_fix = scanned.len() == array.len();
      let mut previous: Option<&str> = None;
      let mut violations: Vec<PendingViolation> = Vec::new();

      for (index, entry) in array.iter().enumerate() {
        let Some(path_value) = entry.get("path").and_then(toml::Value::as_str) else {
          can_fix = false;
          continue;
        };
        let block_option = scanned.get(index);
        let line =
          block_option.map_or_else(|| find_literal_line(raw, path_value), |b| b.header_line);
        let span = block_option.map(|b| b.header_span);
        if let Some(previous_path) = previous
          && path_value < previous_path
        {
          violations.push(PendingViolation {
            line,
            span,
            message: format!(
              "Unsorted `[[{key}]]` entry '{path_value}' after '{previous_path}'; sort `[[{key}]]` entries alphabetically by `path`."
            ),
          });
        } else {
          previous = Some(path_value);
        }
        if let Some(b) = block_option {
          blocks.push(TomlTableBlock {
            sort_key: path_value.to_owned(),
            header_line: b.header_line,
            body_end_line: b.body_end_line,
          });
        }
      }

      if !violations.is_empty() {
        let edits = if can_fix {
          build_toml_table_array_edits(&context, &blocks, &tables.all_header_lines)
        } else {
          Vec::new()
        };
        emit_pending_violations(path, violations, &edits, diagnostics);
      }
    }
  }
  Ok(())
}

fn check_oxlintrc_json(
  path: &RepoPath,
  raw: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  with_parsed_jsonc_root_object(path, raw, |context, root_object, comments| {
    check_jsonc_duplicate_keys(context, root_object, diagnostics);
    if let Some(Expression::ObjectExpression(rules_object)) =
      find_object_property(root_object, "rules")
    {
      check_json_object_keys_sorted(context, rules_object, "rules", comments, diagnostics);
    }
    if let Some(Expression::ArrayExpression(overrides_array)) =
      find_object_property(root_object, "overrides")
    {
      for (i, element) in overrides_array.elements.iter().enumerate() {
        if let Some(Expression::ObjectExpression(override_object)) = element.as_expression()
          && let Some(Expression::ObjectExpression(override_rules)) =
            find_object_property(override_object, "rules")
        {
          let label = format!("overrides[{i}].rules");
          check_json_object_keys_sorted(context, override_rules, &label, comments, diagnostics);
        }
      }
    }
    Ok(())
  })
}

fn check_tarski_toml(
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
        find_toml_key_array_span(raw, &lines, (b.header_line + 1, b.body_end_line), "keys")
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

fn check_project_toml_topology(
  path: &RepoPath,
  raw: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let lines = LineIndex::new(raw);
  let context = SourceLineContext { path, source: raw, lines: &lines };
  check_project_naming_scoped_sorting(&context, &parsed, diagnostics);

  let Some(topology) = parsed.get("topology").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let section_ranges = scan_toml_single_section_ranges(raw, &lines);

  for (key, value) in topology {
    if let Some(array) = value.as_array() {
      let label = format!("[topology].{key}");
      let array_span = section_ranges
        .get("topology")
        .and_then(|&(s, e)| find_toml_key_array_span(raw, &lines, (s + 1, e), key));
      check_toml_string_array_sorted(&context, array, array_span, &label, diagnostics);
    } else if let Some(sub_table) = value.as_table() {
      let sub_section = format!("topology.{key}");
      for (sub_key, sub_value) in sub_table {
        if let Some(array) = sub_value.as_array() {
          let label = format!("[topology.{key}].{sub_key}");
          let array_span = section_ranges
            .get(&sub_section)
            .and_then(|&(s, e)| find_toml_key_array_span(raw, &lines, (s + 1, e), sub_key));
          check_toml_string_array_sorted(&context, array, array_span, &label, diagnostics);
        }
      }
    }
  }
  Ok(())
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
        find_toml_key_array_span(context.source, context.lines, (start + 1, end), array_key)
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
        (start + 1, end),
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
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(scoped) =
    parsed.get("naming").and_then(|table| table.get("scoped")).and_then(toml::Value::as_array)
  else {
    return;
  };
  let tables = scan_toml_table_array_blocks(context.source, context.lines);
  let sections = scan_toml_sections_list(context.source, context.lines);
  let scanned = tables.by_name.get("naming.scoped").map_or(&[][..], Vec::as_slice);
  for (i, item) in scoped.iter().enumerate() {
    let Some(table) = item.as_table() else {
      continue;
    };
    let block = scanned.get(i);
    let range = block.map(|entry| (entry.header_line + 1, entry.body_end_line));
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
      let line_range = (entry.header_line + 1, entry.body_end_line);
      let label = format!("[[naming.scoped]] ({i}) banned_subwords");
      if let Some(inline_span) = find_toml_key_inline_table_span(
        context.source,
        context.lines,
        line_range,
        "banned_subwords",
      ) {
        check_toml_inline_table_sorted(context, inline_span, banned, &label, diagnostics);
      } else {
        let next_boundary = tables
          .all_header_lines
          .iter()
          .copied()
          .find(|&header_line| {
            header_line > entry.header_line
              && !sections.iter().any(|section| {
                section.header_line == header_line && section.name.starts_with("naming.scoped.")
              })
          })
          .unwrap_or_else(|| context.lines.line_count() + 1);
        if let Some(sub_table) = sections.iter().find(|section| {
          section.name == "naming.scoped.banned_subwords"
            && section.header_line > entry.header_line
            && section.header_line < next_boundary
        }) {
          check_banned_subwords_section(context, sub_table, banned, &label, diagnostics);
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
  ordered: &[crate::toml_scan::ScannedSectionKey],
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut previous: Option<(&str, usize)> = None;
  let mut violations = Vec::new();
  for entry in ordered {
    if let Some((previous_key, previous_line)) = previous
      && entry.key.as_str() < previous_key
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
      && entry.key.as_str() < previous_key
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

fn check_json_object_keys_sorted(
  context: &SourceLineContext<'_>,
  object: &ObjectExpression<'_>,
  label: &str,
  comments: &[ByteSpan],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(object_span) = shift_oxc_span(context.source, object.span) else {
    return;
  };
  let mut properties = Vec::new();
  let mut can_fix = true;
  let mut has_duplicate = false;
  let mut seen_keys = BTreeSet::new();
  let mut previous: Option<(String, usize)> = None;
  let mut violations: Vec<PendingViolation> = Vec::new();

  for property_kind in &object.properties {
    let ObjectPropertyKind::ObjectProperty(property) = property_kind else {
      can_fix = false;
      continue;
    };
    let (Some(key), Some(key_span), Some(property_span)) = (
      extract_property_key_name(&property.key),
      shift_oxc_span(context.source, property.key.span()),
      shift_oxc_span(context.source, property.span),
    ) else {
      can_fix = false;
      continue;
    };
    if !seen_keys.insert(key.clone()) {
      has_duplicate = true;
    }
    let line = line_number_at_offset(context.source, property_span.start());
    if let Some((previous_key, previous_line)) = &previous
      && key < *previous_key
    {
      violations.push(PendingViolation {
        line,
        span: Some(key_span),
        message: format!(
          "Unsorted rule '{key}' after '{previous_key}' (line {previous_line}) in `{label}`; sort rule keys alphabetically."
        ),
      });
    } else {
      previous = Some((key.clone(), line));
    }
    properties.push(JsoncSortableItem { sort_key: key, span: property_span });
  }

  if violations.is_empty() {
    return;
  }
  let edits = if can_fix && !has_duplicate {
    build_jsonc_container_sort_edits(context, object_span, &properties, comments)
  } else {
    Vec::new()
  };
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

fn find_literal_line(raw: &str, needle: &str) -> usize {
  let quoted = format!("\"{needle}\"");
  raw
    .find(&quoted)
    .or_else(|| raw.find(needle))
    .map_or(1, |offset| line_number_at_offset(raw, offset))
}

#[cfg(test)]
#[path = "config_sort_test.rs"]
mod tests;
