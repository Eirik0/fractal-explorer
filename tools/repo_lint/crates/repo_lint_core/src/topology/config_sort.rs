//! Deterministic `config-sorted` gate across Cargo lint tables, `.clippy.toml`, `.oxlintrc.json`,
//! `repo_lint.toml`, `project.toml`, and `tools/dictionaries/*.txt`.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ObjectExpression, ObjectPropertyKind, PropertyKey, Statement};
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;

use crate::config::{DEFAULT_CONFIG_NAME, RepoLintConfig, has_ext, line_number_at_offset};
use crate::diagnostics::{Diagnostic, LintError};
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
  let section_keys = scan_toml_section_keys(raw);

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
    let Some(ordered) = section_keys.get(header) else {
      continue;
    };
    let mut prev: Option<(u8, &str, usize)> = None;
    for (key, line) in ordered {
      let is_group = tbl
        .get(key.as_str())
        .and_then(toml::Value::as_table)
        .and_then(|t| t.get("priority"))
        .and_then(toml::Value::as_integer)
        == Some(-1);
      let band = u8::from(!is_group);
      if let Some((prev_band, prev_key, prev_line)) = prev
        && (band, key.as_str()) < (prev_band, prev_key)
      {
        let msg = if band == 0 && prev_band == 1 {
          format!(
            "Lint group '{key}' (`priority = -1`) in `[{header}]` must appear in the top group header band above individual lint '{prev_key}' (line {prev_line})."
          )
        } else {
          format!(
            "Unsorted lint '{key}' after '{prev_key}' (line {prev_line}) in `[{header}]`; sort lint keys alphabetically within each priority band."
          )
        };
        diags.push(Diagnostic::error(rel, *line, "config-sorted", msg));
      } else {
        prev = Some((band, key.as_str(), *line));
      }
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
  for (key, val) in tbl {
    if key.starts_with("disallowed-")
      && let Some(arr) = val.as_array()
    {
      let mut prev: Option<&str> = None;
      for entry in arr {
        if let Some(path_val) = entry.get("path").and_then(toml::Value::as_str) {
          if let Some(prev_path) = prev
            && path_val < prev_path
          {
            diags.push(Diagnostic::error(
              ".clippy.toml",
              find_literal_line(raw, path_val),
              "config-sorted",
              format!(
                "Unsorted `[[{key}]]` entry '{path_val}' after '{prev_path}'; sort `[[{key}]]` entries alphabetically by `path`."
              ),
            ));
          } else {
            prev = Some(path_val);
          }
        }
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

  if let Some(Expression::ObjectExpression(rules_obj)) = find_object_prop(root_obj, "rules") {
    check_json_object_keys_sorted(".oxlintrc.json", raw, rules_obj, "rules", diags);
  }
  if let Some(Expression::ArrayExpression(overrides_arr)) = find_object_prop(root_obj, "overrides")
  {
    for (idx, elem) in overrides_arr.elements.iter().enumerate() {
      if let Some(Expression::ObjectExpression(ov_obj)) = elem.as_expression()
        && let Some(Expression::ObjectExpression(ov_rules)) = find_object_prop(ov_obj, "rules")
      {
        let label = format!("overrides[{idx}].rules");
        check_json_object_keys_sorted(".oxlintrc.json", raw, ov_rules, &label, diags);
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
  if let Some(arr) = parsed.get("thresholds").and_then(toml::Value::as_array) {
    let mut prev_file: Option<&str> = None;
    for entry in arr {
      if let Some(file_val) = entry.get("file").and_then(toml::Value::as_str) {
        if let Some(prev) = prev_file
          && file_val < prev
        {
          diags.push(Diagnostic::error(
            rel,
            find_literal_line(raw, file_val),
            "config-sorted",
            format!(
              "Unsorted `[[thresholds]]` entry '{file_val}' after '{prev}'; sort `[[thresholds]]` entries alphabetically by `file`."
            ),
          ));
        } else {
          prev_file = Some(file_val);
        }
        if let Some(keys_arr) = entry.get("keys").and_then(toml::Value::as_array) {
          let label = format!("[[thresholds]] ({file_val}) keys");
          check_toml_string_array_sorted(rel, raw, keys_arr, &label, diags);
        }
      }
    }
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
  for (key, val) in topology {
    if let Some(arr) = val.as_array() {
      let label = format!("[topology].{key}");
      check_toml_string_array_sorted(rel, raw, arr, &label, diags);
    } else if let Some(sub_tbl) = val.as_table() {
      for (sub_key, sub_val) in sub_tbl {
        if let Some(arr) = sub_val.as_array() {
          let label = format!("[topology.{key}].{sub_key}");
          check_toml_string_array_sorted(rel, raw, arr, &label, diags);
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
  let mut prev: Option<(&str, usize)> = None;
  for (idx, raw_line) in raw.lines().enumerate() {
    let line_no = idx + 1;
    let word = raw_line.trim();
    if word.is_empty() || word.starts_with('#') {
      continue;
    }
    if let Some((prev_word, prev_line)) = prev {
      match word.cmp(prev_word) {
        Ordering::Equal => {
          diags.push(Diagnostic::error(
            rel,
            line_no,
            "config-sorted",
            format!("Duplicate dictionary entry '{word}' after line {prev_line} in `{rel}`."),
          ));
        }
        Ordering::Less => {
          diags.push(Diagnostic::error(
            rel,
            line_no,
            "config-sorted",
            format!(
              "Unsorted dictionary entry '{word}' after '{prev_word}' (line {prev_line}) in `{rel}`; sort dictionary words alphabetically."
            ),
          ));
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
        diags.push(Diagnostic::error(
          rel,
          line_no,
          "config-sorted",
          format!("Duplicate dictionary entry '{word}' already declared in `{first_rel}`."),
        ));
      }
    } else {
      seen_across_dicts.insert(word.to_owned(), rel.to_owned());
    }
  }
}

fn check_toml_string_array_sorted(
  rel: &str,
  raw: &str,
  arr: &[toml::Value],
  label: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let mut prev: Option<&str> = None;
  for item in arr.iter().filter_map(toml::Value::as_str) {
    if let Some(prev_item) = prev
      && item < prev_item
    {
      diags.push(Diagnostic::error(
        rel,
        find_literal_line(raw, item),
        "config-sorted",
        format!(
          "Unsorted entry '{item}' after '{prev_item}' in `{label}`; sort string array entries alphabetically."
        ),
      ));
    } else {
      prev = Some(item);
    }
  }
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
  rel: &str,
  raw: &str,
  obj: &ObjectExpression<'_>,
  label: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let mut prev: Option<(String, usize)> = None;
  for prop_kind in &obj.properties {
    if let ObjectPropertyKind::ObjectProperty(prop) = prop_kind
      && let Some(key) = extract_prop_key_name(&prop.key)
    {
      let prefix_len = u32::try_from(OXLINT_WRAP_PREFIX.len()).unwrap_or(0);
      let raw_offset = usize::try_from(prop.span.start.saturating_sub(prefix_len)).unwrap_or(0);
      let line = line_number_at_offset(raw, raw_offset);
      if let Some((prev_key, prev_line)) = &prev
        && key < *prev_key
      {
        diags.push(Diagnostic::error(
          rel,
          line,
          "config-sorted",
          format!(
            "Unsorted rule '{key}' after '{prev_key}' (line {prev_line}) in `{label}`; sort rule keys alphabetically."
          ),
        ));
      } else {
        prev = Some((key, line));
      }
    }
  }
}

fn extract_prop_key_name(key: &PropertyKey<'_>) -> Option<String> {
  key
    .static_name()
    .and_then(oxc_ast::StaticPropertyName::into_cow_str)
    .map(std::borrow::Cow::into_owned)
}

type SectionKeyMap = BTreeMap<String, Vec<(String, usize)>>;

fn scan_toml_section_keys(raw: &str) -> SectionKeyMap {
  let mut map = SectionKeyMap::new();
  let mut current_section: Option<String> = None;
  let mut nesting_depth = 0usize;

  for (idx, raw_line) in raw.lines().enumerate() {
    let line_no = idx + 1;
    let stripped = strip_toml_line_comment(raw_line).trim();
    if stripped.is_empty() {
      continue;
    }
    if nesting_depth > 0 {
      nesting_depth = update_toml_nesting(nesting_depth, stripped);
      continue;
    }
    if stripped.starts_with("[[") {
      current_section = None;
      continue;
    }
    if stripped.starts_with('[') && stripped.ends_with(']') {
      let inner = &stripped[1..stripped.len() - 1];
      let normalized = inner.split('.').map(|s| unquote_toml_key(s.trim())).collect::<Vec<_>>();
      current_section = Some(normalized.join("."));
      continue;
    }
    if let Some((raw_key, rhs)) = split_toml_key_value(stripped) {
      if let Some(sec) = &current_section {
        map.entry(sec.clone()).or_default().push((unquote_toml_key(raw_key.trim()), line_no));
      }
      nesting_depth = update_toml_nesting(0, rhs);
    }
  }
  map
}

fn strip_toml_line_comment(line: &str) -> &str {
  let bytes = line.as_bytes();
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  for (idx, &b) in bytes.iter().enumerate() {
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if b == b'#' {
      return &line[..idx];
    }
  }
  line
}

fn split_toml_key_value(line: &str) -> Option<(&str, &str)> {
  let bytes = line.as_bytes();
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  for (idx, &b) in bytes.iter().enumerate() {
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if b == b'=' {
      return Some((&line[..idx], &line[idx + 1..]));
    }
  }
  None
}

fn update_toml_nesting(mut depth: usize, fragment: &str) -> usize {
  let bytes = fragment.as_bytes();
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  for &b in bytes {
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if matches!(b, b'[' | b'{') {
      depth += 1;
    } else if matches!(b, b']' | b'}') {
      depth = depth.saturating_sub(1);
    }
  }
  depth
}

fn unquote_toml_key(raw: &str) -> String {
  if raw.len() >= 2
    && ((raw.starts_with('"') && raw.ends_with('"'))
      || (raw.starts_with('\'') && raw.ends_with('\'')))
  {
    raw[1..raw.len() - 1].to_owned()
  } else {
    raw.to_owned()
  }
}

fn find_literal_line(raw: &str, needle: &str) -> usize {
  let quoted = format!("\"{needle}\"");
  raw.find(&quoted).or_else(|| raw.find(needle)).map_or(1, |pos| line_number_at_offset(raw, pos))
}

#[cfg(test)]
#[path = "config_sort_test.rs"]
mod tests;
