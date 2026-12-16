//! Deterministic `config-sorted` gate across Cargo lint tables, `.clippy.toml`, `.oxlintrc.json`,
//! `repo_lint.toml`, `project.toml`, and `tools/dictionaries/*.txt`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::Comment;
use oxc_ast::ast::{Expression, ObjectExpression, ObjectPropertyKind, PropertyKey, Statement};
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};

use super::config_fix::{
  CargoLintEntry,
  JsoncPropSpan,
  TomlTableBlock,
  build_cargo_section_edits,
  build_dictionary_sort_edits,
  build_jsonc_object_sort_edits,
  build_toml_string_array_edits,
  build_toml_table_array_edits,
};
use super::toml_scan::{
  find_toml_key_array_span,
  scan_toml_sections_detailed,
  scan_toml_single_section_ranges,
  scan_toml_table_array_blocks,
};
use crate::config::{DEFAULT_CONFIG_NAME, RepoLintConfig, has_ext, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, LintError, TextEdit};
use crate::rules::text_fix::{LineIndex, PendingViolation, SourceLineCtx};
use crate::vfs::RepoVfs;

pub(super) fn check_config_sorting(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for rel in vfs.files() {
    if rel == "Cargo.toml" || rel.ends_with("/Cargo.toml") {
      let raw = vfs.read_utf8(rel)?;
      check_cargo_lint_tables(rel, raw, diags)?;
    }
  }
  if file_set.contains(".clippy.toml") {
    let raw = vfs.read_utf8(".clippy.toml")?;
    check_clippy_toml(raw, diags)?;
  }
  if file_set.contains(".oxlintrc.json") {
    let raw = vfs.read_utf8(".oxlintrc.json")?;
    check_oxlintrc_json(raw, diags)?;
  }
  if file_set.contains(DEFAULT_CONFIG_NAME) {
    let raw = vfs.read_utf8(DEFAULT_CONFIG_NAME)?;
    check_repo_lint_toml(DEFAULT_CONFIG_NAME, raw, diags)?;
  }
  let proj_rel = cfg.general.project_manifest_path.as_str();
  if !proj_rel.is_empty() && file_set.contains(proj_rel) {
    let raw = vfs.read_utf8(proj_rel)?;
    check_project_toml_topology(proj_rel, raw, diags)?;
  }
  check_spelling_dictionaries(vfs, diags)?;
  Ok(())
}

pub(super) fn check_config_sorting_file(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if rel == "Cargo.toml" || rel.ends_with("/Cargo.toml") {
    check_cargo_lint_tables(rel, vfs.read_utf8(rel)?, diags)?;
  } else if rel == ".clippy.toml" {
    check_clippy_toml(vfs.read_utf8(rel)?, diags)?;
  } else if rel == ".oxlintrc.json" {
    check_oxlintrc_json(vfs.read_utf8(rel)?, diags)?;
  } else if rel == DEFAULT_CONFIG_NAME {
    check_repo_lint_toml(rel, vfs.read_utf8(rel)?, diags)?;
  } else if !cfg.general.project_manifest_path.is_empty()
    && rel == cfg.general.project_manifest_path
  {
    check_project_toml_topology(rel, vfs.read_utf8(rel)?, diags)?;
  } else if rel.starts_with("tools/dictionaries/") && has_ext(rel, "txt") {
    check_spelling_dictionaries(vfs, diags)?;
  }
  Ok(())
}

fn check_cargo_lint_tables(
  rel: &str,
  raw: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: rel.to_owned(), message: err.to_string() })?;
  let lines = LineIndex::new(raw);
  let ctx = SourceLineCtx { rel, source: raw, lines: &lines };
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

  for (header, opt_val) in sections {
    let Some(tbl) = opt_val.and_then(toml::Value::as_table) else {
      continue;
    };
    let Some((header_line, ordered)) = section_keys.get(header) else {
      continue;
    };
    let mut entries = Vec::with_capacity(ordered.len());
    let mut prev: Option<(u8, &str, usize)> = None;
    let mut violations: Vec<PendingViolation> = Vec::new();

    for item in ordered {
      let is_group = tbl
        .get(item.key.as_str())
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("priority"))
        .and_then(toml::Value::as_integer)
        == Some(-1);
      let band = u8::from(!is_group);
      if let Some((prev_band, prev_key, prev_line)) = prev
        && (band, item.key.as_str()) < (prev_band, prev_key)
      {
        let message = if band == 0 && prev_band == 1 {
          format!(
            "Lint group '{}' (`priority = -1`) in `[{header}]` must appear in the top group header band above individual lint '{prev_key}' (line {prev_line}).",
            item.key
          )
        } else {
          format!(
            "Unsorted lint '{}' after '{prev_key}' (line {prev_line}) in `[{header}]`; sort lint keys alphabetically within each priority band.",
            item.key
          )
        };
        violations.push(PendingViolation {
          line: item.start_line,
          span: Some(item.key_span),
          message,
        });
      } else {
        prev = Some((band, item.key.as_str(), item.start_line));
      }
      entries.push(CargoLintEntry {
        key: item.key.clone(),
        start_line: item.start_line,
        end_line: item.end_line,
        band,
      });
    }

    if !violations.is_empty() {
      let edits = build_cargo_section_edits(&ctx, *header_line, &entries);
      emit_pending_violations(rel, violations, &edits, diags);
    }
  }
  Ok(())
}

fn check_clippy_toml(raw: &str, diags: &mut Vec<Diagnostic>) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw).map_err(|err| LintError::Parse {
    path: ".clippy.toml".to_owned(),
    message: err.to_string(),
  })?;
  let Some(tbl) = parsed.as_table() else {
    return Ok(());
  };
  let lines = LineIndex::new(raw);
  let ctx = SourceLineCtx { rel: ".clippy.toml", source: raw, lines: &lines };
  let tables = scan_toml_table_array_blocks(raw, &lines);

  for (key, val) in tbl {
    if key.starts_with("disallowed-")
      && let Some(arr) = val.as_array()
    {
      let scanned = tables.by_name.get(key.as_str()).map_or(&[][..], Vec::as_slice);
      let mut blocks = Vec::new();
      let mut can_fix = scanned.len() == arr.len();
      let mut prev: Option<&str> = None;
      let mut violations: Vec<PendingViolation> = Vec::new();

      for (idx, entry) in arr.iter().enumerate() {
        let Some(path_val) = entry.get("path").and_then(toml::Value::as_str) else {
          can_fix = false;
          continue;
        };
        let block_opt = scanned.get(idx);
        let line = block_opt.map_or_else(|| find_literal_line(raw, path_val), |b| b.header_line);
        let span = block_opt.map(|b| b.header_span);
        if let Some(prev_path) = prev
          && path_val < prev_path
        {
          violations.push(PendingViolation {
            line,
            span,
            message: format!(
              "Unsorted `[[{key}]]` entry '{path_val}' after '{prev_path}'; sort `[[{key}]]` entries alphabetically by `path`."
            ),
          });
        } else {
          prev = Some(path_val);
        }
        if let Some(b) = block_opt {
          blocks.push(TomlTableBlock {
            sort_key: path_val.to_owned(),
            header_line: b.header_line,
            body_end_line: b.body_end_line,
          });
        }
      }

      if !violations.is_empty() {
        let edits = if can_fix {
          build_toml_table_array_edits(&ctx, &blocks, &tables.all_header_lines)
        } else {
          Vec::new()
        };
        emit_pending_violations(".clippy.toml", violations, &edits, diags);
      }
    }
  }
  Ok(())
}

const OXLINT_WRAP_PREFIX: &str = "const _cfg = ";

fn check_oxlintrc_json(raw: &str, diags: &mut Vec<Diagnostic>) -> Result<(), LintError> {
  let wrapped = format!("{OXLINT_WRAP_PREFIX}{raw}\n;");
  let allocator = Allocator::default();
  let parsed = OxcParser::new(&allocator, &wrapped, SourceType::ts()).parse();
  if let Some(err) = parsed.diagnostics.first() {
    return Err(LintError::Parse { path: ".oxlintrc.json".to_owned(), message: err.to_string() });
  }
  let Some(Statement::VariableDeclaration(var_decl)) = parsed.program.body.first() else {
    return Ok(());
  };
  let Some(Expression::ObjectExpression(root_obj)) =
    var_decl.declarations.first().and_then(|d| d.init.as_ref())
  else {
    return Ok(());
  };

  let lines = LineIndex::new(raw);
  let ctx = SourceLineCtx { rel: ".oxlintrc.json", source: raw, lines: &lines };
  let comments = shift_oxlint_comments(raw, &parsed.program.comments);

  if let Some(Expression::ObjectExpression(rules_obj)) = find_object_prop(root_obj, "rules") {
    check_json_object_keys_sorted(&ctx, rules_obj, "rules", &comments, diags);
  }
  if let Some(Expression::ArrayExpression(overrides_arr)) = find_object_prop(root_obj, "overrides")
  {
    for (idx, elem) in overrides_arr.elements.iter().enumerate() {
      if let Some(Expression::ObjectExpression(ov_obj)) = elem.as_expression()
        && let Some(Expression::ObjectExpression(ov_rules)) = find_object_prop(ov_obj, "rules")
      {
        let label = format!("overrides[{idx}].rules");
        check_json_object_keys_sorted(&ctx, ov_rules, &label, &comments, diags);
      }
    }
  }
  Ok(())
}

fn check_repo_lint_toml(
  rel: &str,
  raw: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: rel.to_owned(), message: err.to_string() })?;
  let Some(arr) = parsed.get("thresholds").and_then(toml::Value::as_array) else {
    return Ok(());
  };

  let lines = LineIndex::new(raw);
  let ctx = SourceLineCtx { rel, source: raw, lines: &lines };
  let tables = scan_toml_table_array_blocks(raw, &lines);
  let scanned = tables.by_name.get("thresholds").map_or(&[][..], Vec::as_slice);
  let mut blocks = Vec::new();
  let mut can_fix_blocks = scanned.len() == arr.len();
  let mut prev_file: Option<&str> = None;
  let mut block_violations: Vec<PendingViolation> = Vec::new();

  for (idx, entry) in arr.iter().enumerate() {
    let Some(file_val) = entry.get("file").and_then(toml::Value::as_str) else {
      can_fix_blocks = false;
      continue;
    };
    let block_opt = scanned.get(idx);
    let line = block_opt.map_or_else(|| find_literal_line(raw, file_val), |b| b.header_line);
    let span = block_opt.map(|b| b.header_span);
    if let Some(prev) = prev_file
      && file_val < prev
    {
      block_violations.push(PendingViolation {
        line,
        span,
        message: format!(
          "Unsorted `[[thresholds]]` entry '{file_val}' after '{prev}'; sort `[[thresholds]]` entries alphabetically by `file`."
        ),
      });
    } else {
      prev_file = Some(file_val);
    }

    if let Some(b) = block_opt {
      blocks.push(TomlTableBlock {
        sort_key: file_val.to_owned(),
        header_line: b.header_line,
        body_end_line: b.body_end_line,
      });
    }

    if let Some(keys_arr) = entry.get("keys").and_then(toml::Value::as_array) {
      let label = format!("[[thresholds]] ({file_val}) keys");
      let array_span = block_opt.and_then(|b| {
        find_toml_key_array_span(raw, &lines, (b.header_line + 1, b.body_end_line), "keys")
      });
      check_toml_string_array_sorted(&ctx, keys_arr, array_span, &label, diags);
    }
  }

  if !block_violations.is_empty() {
    let edits = if can_fix_blocks {
      build_toml_table_array_edits(&ctx, &blocks, &tables.all_header_lines)
    } else {
      Vec::new()
    };
    emit_pending_violations(rel, block_violations, &edits, diags);
  }
  Ok(())
}

fn check_project_toml_topology(
  rel: &str,
  raw: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: rel.to_owned(), message: err.to_string() })?;
  let Some(topology) = parsed.get("topology").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let lines = LineIndex::new(raw);
  let ctx = SourceLineCtx { rel, source: raw, lines: &lines };
  let section_ranges = scan_toml_single_section_ranges(raw, &lines);

  for (key, val) in topology {
    if let Some(arr) = val.as_array() {
      let label = format!("[topology].{key}");
      let array_span = section_ranges
        .get("topology")
        .and_then(|&(s, e)| find_toml_key_array_span(raw, &lines, (s + 1, e), key));
      check_toml_string_array_sorted(&ctx, arr, array_span, &label, diags);
    } else if let Some(sub_tbl) = val.as_table() {
      let sub_section = format!("topology.{key}");
      for (sub_key, sub_val) in sub_tbl {
        if let Some(arr) = sub_val.as_array() {
          let label = format!("[topology.{key}].{sub_key}");
          let array_span = section_ranges
            .get(&sub_section)
            .and_then(|&(s, e)| find_toml_key_array_span(raw, &lines, (s + 1, e), sub_key));
          check_toml_string_array_sorted(&ctx, arr, array_span, &label, diags);
        }
      }
    }
  }
  Ok(())
}

fn check_spelling_dictionaries(
  vfs: &RepoVfs,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let mut seen_across_dicts: BTreeMap<String, String> = BTreeMap::new();
  for rel in vfs.files() {
    if rel.starts_with("tools/dictionaries/") && has_ext(rel, "txt") {
      let raw = vfs.read_utf8(rel)?;
      check_single_dictionary_file(rel, raw, &mut seen_across_dicts, diags);
    }
  }
  Ok(())
}

fn check_single_dictionary_file(
  rel: &str,
  raw: &str,
  seen_across_dicts: &mut BTreeMap<String, String>,
  diags: &mut Vec<Diagnostic>,
) {
  let lines = LineIndex::new(raw);
  let mut prev: Option<(&str, usize)> = None;
  let mut intra_violations: Vec<PendingViolation> = Vec::new();

  for line_no in 1..=lines.line_count() {
    let line_text = lines.line_text(raw, line_no);
    let word = line_text.trim();
    if word.is_empty() || word.starts_with('#') {
      continue;
    }
    let lead_ws = line_text.len() - line_text.trim_start().len();
    let word_start = lines.line_start(line_no) + lead_ws;
    let word_span = ByteSpan::new(word_start, word_start + word.len());

    if let Some((prev_word, prev_line)) = prev {
      match word.cmp(prev_word) {
        Ordering::Equal => {
          intra_violations.push(PendingViolation {
            line: line_no,
            span: Some(word_span),
            message: format!(
              "Duplicate dictionary entry '{word}' after line {prev_line} in `{rel}`."
            ),
          });
        }
        Ordering::Less => {
          intra_violations.push(PendingViolation {
            line: line_no,
            span: Some(word_span),
            message: format!(
              "Unsorted dictionary entry '{word}' after '{prev_word}' (line {prev_line}) in `{rel}`; sort dictionary words alphabetically."
            ),
          });
        }
        Ordering::Greater => {
          prev = Some((word, line_no));
        }
      }
    } else {
      prev = Some((word, line_no));
    }

    if let Some(first_rel) = seen_across_dicts.get(word) {
      if first_rel != rel {
        diags.push(
          Diagnostic::error(
            rel,
            line_no,
            "config-sorted",
            format!("Duplicate dictionary entry '{word}' already declared in `{first_rel}`."),
          )
          .with_span(word_span),
        );
      }
    } else {
      seen_across_dicts.insert(word.to_owned(), rel.to_owned());
    }
  }

  if !intra_violations.is_empty() {
    let edits = build_dictionary_sort_edits(rel, raw);
    emit_pending_violations(rel, intra_violations, &edits, diags);
  }
}

fn check_toml_string_array_sorted(
  ctx: &SourceLineCtx<'_>,
  arr: &[toml::Value],
  array_span: Option<ByteSpan>,
  label: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let decoded: Vec<&str> = arr.iter().filter_map(toml::Value::as_str).collect();
  if decoded.len() != arr.len() {
    return;
  }
  let mut prev: Option<&str> = None;
  let mut violations: Vec<PendingViolation> = Vec::new();
  for &item in &decoded {
    if let Some(prev_item) = prev
      && item < prev_item
    {
      let (line, span) = find_literal_in_optional_span(ctx.source, item, array_span);
      violations.push(PendingViolation {
        line,
        span,
        message: format!(
          "Unsorted entry '{item}' after '{prev_item}' in `{label}`; sort string array entries alphabetically."
        ),
      });
    } else {
      prev = Some(item);
    }
  }
  if violations.is_empty() {
    return;
  }
  let edits: Vec<TextEdit> =
    array_span.map_or_else(Vec::new, |sp| build_toml_string_array_edits(ctx, sp, &decoded));
  emit_pending_violations(ctx.rel, violations, &edits, diags);
}

fn find_object_prop<'a, 'b>(
  obj: &'b ObjectExpression<'a>,
  target: &str,
) -> Option<&'b Expression<'a>> {
  for prop_kind in &obj.properties {
    if let ObjectPropertyKind::ObjectProperty(prop) = prop_kind
      && extract_prop_key_name(&prop.key).as_deref() == Some(target)
    {
      return Some(&prop.value);
    }
  }
  None
}

fn check_json_object_keys_sorted(
  ctx: &SourceLineCtx<'_>,
  obj: &ObjectExpression<'_>,
  label: &str,
  comments: &[ByteSpan],
  diags: &mut Vec<Diagnostic>,
) {
  let Some(obj_span) = shift_oxc_span(ctx.source, obj.span) else {
    return;
  };
  let mut props = Vec::new();
  let mut can_fix = true;
  let mut prev: Option<(String, usize)> = None;
  let mut violations: Vec<PendingViolation> = Vec::new();

  for prop_kind in &obj.properties {
    let ObjectPropertyKind::ObjectProperty(prop) = prop_kind else {
      can_fix = false;
      continue;
    };
    let (Some(key), Some(key_span), Some(prop_span)) = (
      extract_prop_key_name(&prop.key),
      shift_oxc_span(ctx.source, prop.key.span()),
      shift_oxc_span(ctx.source, prop.span),
    ) else {
      can_fix = false;
      continue;
    };
    let line = line_number_at_offset(ctx.source, prop_span.start());
    if let Some((prev_key, prev_line)) = &prev
      && key < *prev_key
    {
      violations.push(PendingViolation {
        line,
        span: Some(key_span),
        message: format!(
          "Unsorted rule '{key}' after '{prev_key}' (line {prev_line}) in `{label}`; sort rule keys alphabetically."
        ),
      });
    } else {
      prev = Some((key.clone(), line));
    }
    props.push(JsoncPropSpan { key, prop_span });
  }

  if violations.is_empty() {
    return;
  }
  let edits = if can_fix {
    build_jsonc_object_sort_edits(ctx, obj_span, &props, comments)
  } else {
    Vec::new()
  };
  emit_pending_violations(ctx.rel, violations, &edits, diags);
}

fn emit_pending_violations(
  rel: &str,
  violations: Vec<PendingViolation>,
  edits: &[TextEdit],
  diags: &mut Vec<Diagnostic>,
) {
  for v in violations {
    let mut diag =
      Diagnostic::error(rel, v.line, "config-sorted", v.message).with_edits(edits.to_vec());
    if let Some(sp) = v.span {
      diag = diag.with_span(sp);
    }
    diags.push(diag);
  }
}

fn shift_oxlint_comments(raw: &str, comments: &[Comment]) -> Vec<ByteSpan> {
  comments.iter().filter_map(|c| shift_oxc_span(raw, c.span)).collect()
}

fn shift_oxc_span(raw: &str, span: oxc_span::Span) -> Option<ByteSpan> {
  let prefix_len = u32::try_from(OXLINT_WRAP_PREFIX.len()).ok()?;
  let start = usize::try_from(span.start.checked_sub(prefix_len)?).ok()?;
  let end = usize::try_from(span.end.checked_sub(prefix_len)?).ok()?;
  if start <= end && end <= raw.len() && raw.is_char_boundary(start) && raw.is_char_boundary(end) {
    Some(ByteSpan::new(start, end))
  } else {
    None
  }
}

fn extract_prop_key_name(key: &PropertyKey<'_>) -> Option<String> {
  key
    .static_name()
    .and_then(oxc_ast::StaticPropertyName::into_cow_str)
    .map(std::borrow::Cow::into_owned)
}

fn find_literal_in_optional_span(
  raw: &str,
  needle: &str,
  scope: Option<ByteSpan>,
) -> (usize, Option<ByteSpan>) {
  let quoted = format!("\"{needle}\"");
  if let Some(sp) = scope
    && let Some(rel_pos) = raw[sp.start()..sp.end()].find(&quoted)
  {
    let start = sp.start() + rel_pos;
    let end = start + quoted.len();
    return (line_number_at_offset(raw, start), Some(ByteSpan::new(start, end)));
  }
  (find_literal_line(raw, needle), None)
}

fn find_literal_line(raw: &str, needle: &str) -> usize {
  let quoted = format!("\"{needle}\"");
  raw.find(&quoted).or_else(|| raw.find(needle)).map_or(1, |pos| line_number_at_offset(raw, pos))
}

#[cfg(test)]
#[path = "config_sort_test.rs"]
mod tests;
