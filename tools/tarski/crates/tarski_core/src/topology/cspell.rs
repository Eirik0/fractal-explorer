//! Deterministic `cspell` dictionary and `.cspell.json` hygiene verifier (`config-sorted`,
//! `cspell-dictionary-format`, and `cspell-dictionary-parity`) across batch and LSP single-file
//! entrypoints.

mod word_lists;

use std::collections::BTreeSet;

use oxc_ast::ast::{Expression, ObjectExpression};
use oxc_span::GetSpan;

pub(crate) use self::word_lists::{DICTIONARIES_DIR_PREFIX, DICTIONARY_FILE_EXT};
use self::word_lists::{check_dictionary_word_lists, is_dictionary_file};
use super::config_fix::{
  RULE_CONFIG_SORTED,
  check_jsonc_string_array_sorted,
  find_object_prop,
  find_object_prop_with_key_span,
  line_at_oxc_span,
  with_parsed_jsonc_root_object,
};
use crate::diagnostics::{ByteSpan, Diagnostic, LintError, RepoPath};
use crate::rules::text_fix::SourceLineCtx;
use crate::vfs::RepoVfs;

pub(super) const CSPELL_CONFIG_NAME: &str = ".cspell.json";

pub(super) fn check_cspell_and_dictionaries(
  vfs: &RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  run_cspell_checks(vfs, None, diagnostics)
}

pub(super) fn check_cspell_and_dictionaries_file(
  vfs: &RepoVfs,
  rel: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if rel.as_str() != CSPELL_CONFIG_NAME && !is_dictionary_file(rel.as_str()) {
    return Ok(());
  }
  run_cspell_checks(vfs, Some(rel), diagnostics)
}

struct CspellConfigCtx<'a> {
  source_ctx: &'a SourceLineCtx<'a>,
  comments: &'a [ByteSpan],
}

struct DictionaryDefInfo<'a> {
  name: String,
  name_span: Option<ByteSpan>,
  name_line: usize,
  resolved_path: Option<&'a RepoPath>,
}

#[derive(Default)]
struct DictionaryDefTracker<'a> {
  prev_name: Option<(String, usize)>,
  seen_names: BTreeSet<String>,
  seen_paths: BTreeSet<&'a RepoPath>,
  defs: Vec<DictionaryDefInfo<'a>>,
}

fn run_cspell_checks(
  vfs: &RepoVfs,
  target_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let dictionary_files: Vec<&RepoPath> = vfs
    .files_with_prefix(DICTIONARIES_DIR_PREFIX)
    .iter()
    .filter(|rel| is_dictionary_file(rel.as_str()))
    .collect();

  if target_file.is_none_or(|target| is_dictionary_file(target.as_str())) {
    check_dictionary_word_lists(vfs, &dictionary_files, target_file, diagnostics)?;
  }

  if target_file.is_none_or(|target| target.as_str() == CSPELL_CONFIG_NAME)
    && let Some(config_path) = vfs.find_file(CSPELL_CONFIG_NAME)
  {
    let raw = vfs.read_utf8(config_path)?;
    check_cspell_config(config_path, raw, vfs, &dictionary_files, diagnostics)?;
  }
  Ok(())
}

fn check_cspell_config(
  config_path: &RepoPath,
  raw: &str,
  vfs: &RepoVfs,
  dictionary_files: &[&RepoPath],
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  with_parsed_jsonc_root_object(config_path, raw, |source_ctx, root_obj, comments| {
    let cfg_ctx = CspellConfigCtx { source_ctx, comments };

    check_forbidden_inline_word_lists(config_path, raw, root_obj, "root", diagnostics);
    for root_array_key in ["dictionaries", "flagWords", "ignorePaths", "ignoreRegExpList"] {
      if let Some(Expression::ArrayExpression(array_expr)) =
        find_object_prop(root_obj, root_array_key)
      {
        let label = format!(".cspell.json` `{root_array_key}");
        check_jsonc_string_array_sorted(source_ctx, comments, array_expr, &label, diagnostics);
      }
    }

    let (defs, custom_names) = collect_and_check_dictionary_definitions(
      &cfg_ctx,
      root_obj,
      vfs,
      dictionary_files,
      diagnostics,
    );

    check_global_dictionary_attachment(&cfg_ctx, root_obj, &defs, &custom_names, diagnostics);
    check_scoped_settings_and_overrides(&cfg_ctx, root_obj, &custom_names, diagnostics);
    Ok(())
  })
}

fn collect_and_check_dictionary_definitions<'a>(
  cfg_ctx: &CspellConfigCtx<'_>,
  root_obj: &ObjectExpression<'_>,
  vfs: &'a RepoVfs,
  dictionary_files: &[&'a RepoPath],
  diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<DictionaryDefInfo<'a>>, BTreeSet<String>) {
  let config_path = cfg_ctx.source_ctx.rel;
  let raw = cfg_ctx.source_ctx.source;
  let Some((defs_key_span, defs_expr)) =
    find_object_prop_with_key_span(root_obj, "dictionaryDefinitions")
  else {
    for &dict_rel in dictionary_files {
      diagnostics.push(Diagnostic::error(
        config_path,
        1,
        "cspell-dictionary-parity",
        format!(
          "Unregistered dictionary file `{dict_rel}` is missing from `.cspell.json` `dictionaryDefinitions`."
        ),
      ));
    }
    return (Vec::new(), BTreeSet::new());
  };
  let defs_site = line_at_oxc_span(raw, defs_key_span);
  let Expression::ArrayExpression(defs_array) = defs_expr else {
    push_spanned_diagnostic(
      config_path,
      defs_site,
      "cspell-dictionary-parity",
      "`dictionaryDefinitions` in `.cspell.json` must be an array of `{ name, path }` objects."
        .to_owned(),
      diagnostics,
    );
    return (Vec::new(), BTreeSet::new());
  };

  let mut tracker = DictionaryDefTracker::default();

  for member in &defs_array.elements {
    let Some(Expression::ObjectExpression(def_obj)) = member.as_expression() else {
      push_spanned_diagnostic(
        config_path,
        line_at_oxc_span(raw, member.span()),
        "cspell-dictionary-parity",
        "Each `.cspell.json` `dictionaryDefinitions` entry must be a `{ name, path }` object."
          .to_owned(),
        diagnostics,
      );
      continue;
    };
    if let Some(info) = parse_single_dictionary_def(config_path, raw, def_obj, vfs, diagnostics) {
      record_dictionary_def(config_path, info, &mut tracker, diagnostics);
    }
  }

  for &dict_rel in dictionary_files {
    if !tracker.seen_paths.contains(dict_rel) {
      push_spanned_diagnostic(
        config_path,
        defs_site,
        "cspell-dictionary-parity",
        format!(
          "Unregistered dictionary file `{dict_rel}` is missing from `.cspell.json` `dictionaryDefinitions`."
        ),
        diagnostics,
      );
    }
  }
  (tracker.defs, tracker.seen_names)
}

fn parse_single_dictionary_def<'a>(
  config_path: &RepoPath,
  raw: &str,
  def_obj: &ObjectExpression<'_>,
  vfs: &'a RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Option<DictionaryDefInfo<'a>> {
  let (Some(Expression::StringLiteral(name_lit)), Some(Expression::StringLiteral(path_lit))) =
    (find_object_prop(def_obj, "name"), find_object_prop(def_obj, "path"))
  else {
    push_spanned_diagnostic(
      config_path,
      line_at_oxc_span(raw, def_obj.span),
      "cspell-dictionary-parity",
      "Each `.cspell.json` `dictionaryDefinitions` object must declare string `name` and `path`."
        .to_owned(),
      diagnostics,
    );
    return None;
  };

  let raw_name = name_lit.value.as_str()?;
  let (name_line, name_span) = line_at_oxc_span(raw, name_lit.span);
  if raw_name.is_empty() || raw_name.trim() != raw_name {
    push_spanned_diagnostic(
      config_path,
      (name_line, name_span),
      "cspell-dictionary-parity",
      format!(
        "Invalid dictionary `name` '{raw_name}' in `.cspell.json` `dictionaryDefinitions`; names must be non-empty without leading or trailing whitespace."
      ),
      diagnostics,
    );
    return None;
  }

  let name = raw_name.to_owned();
  let raw_path = path_lit.value.as_str()?;
  let has_bad_syntax = raw_path.starts_with('/') || raw_path.contains('\\');
  let resolved_path = if has_bad_syntax {
    None
  } else {
    vfs.find_file(raw_path).filter(|path| is_dictionary_file(path.as_str()))
  };
  if resolved_path.is_none() {
    push_spanned_diagnostic(
      config_path,
      line_at_oxc_span(raw, path_lit.span),
      "cspell-dictionary-parity",
      format!(
        "Dictionary definition '{name}' points to missing or non-standard path '{raw_path}'; expected an existing relative POSIX `tools/dictionaries/*.txt` file."
      ),
      diagnostics,
    );
  }
  Some(DictionaryDefInfo { name, name_span, name_line, resolved_path })
}

fn record_dictionary_def<'a>(
  config_path: &RepoPath,
  info: DictionaryDefInfo<'a>,
  tracker: &mut DictionaryDefTracker<'a>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let site = (info.name_line, info.name_span);
  if let Some((prev, prev_line)) = &tracker.prev_name
    && info.name < *prev
  {
    push_spanned_diagnostic(
      config_path,
      site,
      RULE_CONFIG_SORTED,
      format!(
        "Unsorted `dictionaryDefinitions` entry '{}' after '{prev}' (line {prev_line}); sort definitions alphabetically by `name`.",
        info.name
      ),
      diagnostics,
    );
  } else {
    tracker.prev_name = Some((info.name.clone(), info.name_line));
  }
  if !tracker.seen_names.insert(info.name.clone()) {
    push_spanned_diagnostic(
      config_path,
      site,
      "cspell-dictionary-parity",
      format!(
        "Duplicate dictionary name '{}' in `.cspell.json` `dictionaryDefinitions`.",
        info.name
      ),
      diagnostics,
    );
  }
  if let Some(resolved_path) = info.resolved_path
    && !tracker.seen_paths.insert(resolved_path)
  {
    push_spanned_diagnostic(
      config_path,
      site,
      "cspell-dictionary-parity",
      format!(
        "Duplicate dictionary path `{resolved_path}` in `.cspell.json` `dictionaryDefinitions`."
      ),
      diagnostics,
    );
  }
  tracker.defs.push(info);
}

fn check_global_dictionary_attachment(
  cfg_ctx: &CspellConfigCtx<'_>,
  root_obj: &ObjectExpression<'_>,
  defs: &[DictionaryDefInfo<'_>],
  custom_names: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let config_path = cfg_ctx.source_ctx.rel;
  let raw = cfg_ctx.source_ctx.source;
  let mut root_dicts = BTreeSet::new();
  if let Some(Expression::ArrayExpression(array_expr)) = find_object_prop(root_obj, "dictionaries")
  {
    for member in &array_expr.elements {
      if let Some(Expression::StringLiteral(lit)) = member.as_expression()
        && let Some(dict_name) = lit.value.as_str()
      {
        if let Some(negated) = dict_name.strip_prefix('!') {
          let target_name = negated.trim_start_matches('!');
          if !target_name.is_empty() && custom_names.contains(target_name) {
            push_spanned_diagnostic(
              config_path,
              line_at_oxc_span(raw, lit.span),
              "cspell-dictionary-parity",
              format!(
                "Custom dictionary '{target_name}' must be attached globally in root `.cspell.json` `dictionaries`, not negated ('{dict_name}')."
              ),
              diagnostics,
            );
          }
        } else {
          root_dicts.insert(dict_name);
        }
      }
    }
  }
  for def in defs {
    if !root_dicts.contains(def.name.as_str()) {
      push_spanned_diagnostic(
        config_path,
        (def.name_line, def.name_span),
        "cspell-dictionary-parity",
        format!(
          "Custom dictionary '{}' must be attached globally in root `.cspell.json` `dictionaries`.",
          def.name
        ),
        diagnostics,
      );
    }
  }
}

fn check_scoped_settings_and_overrides(
  cfg_ctx: &CspellConfigCtx<'_>,
  root_obj: &ObjectExpression<'_>,
  custom_names: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let config_path = cfg_ctx.source_ctx.rel;
  let source = cfg_ctx.source_ctx.source;
  if let Some(Expression::ArrayExpression(lang_array)) =
    find_object_prop(root_obj, "languageSettings")
  {
    let mut prev_lang_id: Option<(String, usize)> = None;
    for (i, member) in lang_array.elements.iter().enumerate() {
      let Some(Expression::ObjectExpression(entry_obj)) = member.as_expression() else {
        continue;
      };
      let scope_label = format!("languageSettings[{i}]");
      check_forbidden_inline_word_lists(config_path, source, entry_obj, &scope_label, diagnostics);
      if let Some(Expression::StringLiteral(lang_lit)) = find_object_prop(entry_obj, "languageId")
        && let Some(raw_lang_id) = lang_lit.value.as_str()
      {
        let lang_id = raw_lang_id.to_owned();
        let site = line_at_oxc_span(source, lang_lit.span);
        if let Some((prev, prev_line)) = &prev_lang_id
          && lang_id < *prev
        {
          push_spanned_diagnostic(
            config_path,
            site,
            RULE_CONFIG_SORTED,
            format!(
              "Unsorted `languageSettings` entry '{lang_id}' after '{prev}' (line {prev_line}); sort entries alphabetically by `languageId`."
            ),
            diagnostics,
          );
        } else {
          prev_lang_id = Some((lang_id, site.0));
        }
      }
      check_scoped_dictionaries_prop(cfg_ctx, entry_obj, &scope_label, custom_names, diagnostics);
    }
  }

  if let Some(Expression::ArrayExpression(overrides_array)) =
    find_object_prop(root_obj, "overrides")
  {
    for (i, member) in overrides_array.elements.iter().enumerate() {
      let Some(Expression::ObjectExpression(entry_obj)) = member.as_expression() else {
        continue;
      };
      let scope_label = format!("overrides[{i}]");
      check_forbidden_inline_word_lists(config_path, source, entry_obj, &scope_label, diagnostics);
      check_scoped_dictionaries_prop(cfg_ctx, entry_obj, &scope_label, custom_names, diagnostics);
    }
  }
}

fn check_scoped_dictionaries_prop(
  cfg_ctx: &CspellConfigCtx<'_>,
  entry_obj: &ObjectExpression<'_>,
  scope_label: &str,
  custom_names: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(Expression::ArrayExpression(dict_array)) = find_object_prop(entry_obj, "dictionaries")
  else {
    return;
  };
  let array_label = format!("{scope_label}.dictionaries");
  let full_label = format!(".cspell.json` `{array_label}");
  check_jsonc_string_array_sorted(
    cfg_ctx.source_ctx,
    cfg_ctx.comments,
    dict_array,
    &full_label,
    diagnostics,
  );

  for member in &dict_array.elements {
    let Some(Expression::StringLiteral(lit)) = member.as_expression() else {
      continue;
    };
    let Some(entry_name) = lit.value.as_str() else {
      continue;
    };
    let target_name = entry_name.trim_start_matches('!');
    if !target_name.is_empty() && custom_names.contains(target_name) {
      push_spanned_diagnostic(
        cfg_ctx.source_ctx.rel,
        line_at_oxc_span(cfg_ctx.source_ctx.source, lit.span),
        "cspell-dictionary-parity",
        format!(
          "Custom dictionary '{target_name}' must be attached globally in root `dictionaries`, not scoped or negated ('{entry_name}') inside `{array_label}`."
        ),
        diagnostics,
      );
    }
  }
}

fn check_forbidden_inline_word_lists(
  config_path: &RepoPath,
  raw: &str,
  obj: &ObjectExpression<'_>,
  scope_label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for forbidden in ["words", "ignoreWords"] {
    if let Some((key_span, _)) = find_object_prop_with_key_span(obj, forbidden) {
      push_spanned_diagnostic(
        config_path,
        line_at_oxc_span(raw, key_span),
        "cspell-dictionary-parity",
        format!(
          "Inline `{forbidden}` list in `.cspell.json` ({scope_label}) is forbidden; store domain vocabulary in `tools/dictionaries/*.txt`."
        ),
        diagnostics,
      );
    }
  }
}

fn push_spanned_diagnostic(
  config_path: &RepoPath,
  site: (usize, Option<ByteSpan>),
  rule: &'static str,
  message: String,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (line, span) = site;
  let mut diagnostic = Diagnostic::error(config_path, line, rule, message);
  if let Some(byte_span) = span {
    diagnostic = diagnostic.with_span(byte_span);
  }
  diagnostics.push(diagnostic);
}

#[cfg(test)]
#[path = "cspell_test.rs"]
mod tests;
