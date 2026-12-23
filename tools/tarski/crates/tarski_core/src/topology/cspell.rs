//! Deterministic `cspell` dictionary and `.cspell.json` hygiene verifier (`config-sorted`,
//! `cspell-dictionary-format`, and `cspell-dictionary-parity`) across batch and LSP single-file
//! entrypoints.

mod word_lists;

use std::collections::BTreeSet;

use oxc_ast::ast::{Expression, ObjectExpression};
use oxc_span::GetSpan;

pub(crate) use self::word_lists::{DICTIONARIES_DIR_PREFIX, DICTIONARY_FILE_EXTENSION};
use self::word_lists::{check_dictionary_word_lists, is_dictionary_file};
use super::config_fix::{
  RULE_CONFIG_SORTED,
  check_jsonc_duplicate_keys,
  check_jsonc_string_array_sorted,
  find_object_property,
  find_object_property_with_key_span,
  line_at_oxc_span,
  with_parsed_jsonc_root_object,
};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError};
use crate::rules::text_fix::SourceLineContext;
use crate::vfs::RepoVfs;

pub(super) const CSPELL_CONFIG_NAME: &str = ".cspell.json";

pub(super) fn check_cspell_and_dictionaries(
  vfs: &RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  run_cspell_checks(vfs, None, diagnostics)
}

pub(super) fn check_cspell_and_dictionaries_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if path.as_str() != CSPELL_CONFIG_NAME && !is_dictionary_file(path.as_str()) {
    return Ok(());
  }
  run_cspell_checks(vfs, Some(path), diagnostics)
}

struct CspellConfigContext<'a> {
  source_context: &'a SourceLineContext<'a>,
  comments: &'a [ByteSpan],
}

struct DictionaryDefinitionInfo<'a> {
  name: String,
  name_span: Option<ByteSpan>,
  name_line: usize,
  resolved_path: Option<&'a RepoPath>,
}

#[derive(Default)]
struct DictionaryDefinitionTracker<'a> {
  previous_name: Option<(String, usize)>,
  seen_names: BTreeSet<String>,
  seen_paths: BTreeSet<&'a RepoPath>,
  definitions: Vec<DictionaryDefinitionInfo<'a>>,
}

fn run_cspell_checks(
  vfs: &RepoVfs,
  target_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let dictionary_files: Vec<&RepoPath> = vfs
    .files_with_prefix(DICTIONARIES_DIR_PREFIX)
    .iter()
    .filter(|path| is_dictionary_file(path.as_str()))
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
) -> Result<(), TarskiError> {
  with_parsed_jsonc_root_object(config_path, raw, |source_context, root_object, comments| {
    let config_context = CspellConfigContext { source_context, comments };

    check_jsonc_duplicate_keys(source_context, root_object, diagnostics);
    check_forbidden_inline_word_lists(config_path, raw, root_object, "root", diagnostics);
    for root_array_key in ["dictionaries", "flagWords", "ignorePaths", "ignoreRegExpList"] {
      if let Some(Expression::ArrayExpression(array_expression)) =
        find_object_property(root_object, root_array_key)
      {
        let label = format!(".cspell.json` `{root_array_key}");
        check_jsonc_string_array_sorted(
          source_context,
          comments,
          array_expression,
          &label,
          diagnostics,
        );
      }
    }

    let (definitions, custom_names) = collect_and_check_dictionary_definitions(
      &config_context,
      root_object,
      vfs,
      dictionary_files,
      diagnostics,
    );

    check_global_dictionary_attachment(
      &config_context,
      root_object,
      &definitions,
      &custom_names,
      diagnostics,
    );
    check_scoped_settings_and_overrides(&config_context, root_object, &custom_names, diagnostics);
    Ok(())
  })
}

fn collect_and_check_dictionary_definitions<'a>(
  config_context: &CspellConfigContext<'_>,
  root_object: &ObjectExpression<'_>,
  vfs: &'a RepoVfs,
  dictionary_files: &[&'a RepoPath],
  diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<DictionaryDefinitionInfo<'a>>, BTreeSet<String>) {
  let config_path = config_context.source_context.path;
  let raw = config_context.source_context.source;
  let Some((definitions_key_span, definitions_expression)) =
    find_object_property_with_key_span(root_object, "dictionaryDefinitions")
  else {
    for &dictionary_path in dictionary_files {
      diagnostics.push(Diagnostic::error(
        config_path,
        1,
        "cspell-dictionary-parity",
        format!(
          "Unregistered dictionary file `{dictionary_path}` is missing from `.cspell.json` `dictionaryDefinitions`."
        ),
      ));
    }
    return (Vec::new(), BTreeSet::new());
  };
  let definitions_site = line_at_oxc_span(raw, definitions_key_span);
  let Expression::ArrayExpression(definitions_array) = definitions_expression else {
    push_spanned_diagnostic(
      config_path,
      definitions_site,
      "cspell-dictionary-parity",
      "`dictionaryDefinitions` in `.cspell.json` must be an array of `{ name, path }` objects."
        .to_owned(),
      diagnostics,
    );
    return (Vec::new(), BTreeSet::new());
  };

  let mut tracker = DictionaryDefinitionTracker::default();

  for member in &definitions_array.elements {
    let Some(Expression::ObjectExpression(definition_object)) = member.as_expression() else {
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
    if let Some(info) =
      parse_single_dictionary_definition(config_path, raw, definition_object, vfs, diagnostics)
    {
      record_dictionary_definition(config_path, info, &mut tracker, diagnostics);
    }
  }

  for &dictionary_path in dictionary_files {
    if !tracker.seen_paths.contains(dictionary_path) {
      push_spanned_diagnostic(
        config_path,
        definitions_site,
        "cspell-dictionary-parity",
        format!(
          "Unregistered dictionary file `{dictionary_path}` is missing from `.cspell.json` `dictionaryDefinitions`."
        ),
        diagnostics,
      );
    }
  }
  (tracker.definitions, tracker.seen_names)
}

fn parse_single_dictionary_definition<'a>(
  config_path: &RepoPath,
  raw: &str,
  definition_object: &ObjectExpression<'_>,
  vfs: &'a RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Option<DictionaryDefinitionInfo<'a>> {
  let (
    Some(Expression::StringLiteral(name_literal)),
    Some(Expression::StringLiteral(path_literal)),
  ) = (
    find_object_property(definition_object, "name"),
    find_object_property(definition_object, "path"),
  )
  else {
    push_spanned_diagnostic(
      config_path,
      line_at_oxc_span(raw, definition_object.span),
      "cspell-dictionary-parity",
      "Each `.cspell.json` `dictionaryDefinitions` object must declare string `name` and `path`."
        .to_owned(),
      diagnostics,
    );
    return None;
  };

  let raw_name = name_literal.value.as_str()?;
  let (name_line, name_span) = line_at_oxc_span(raw, name_literal.span);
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
  let raw_path = path_literal.value.as_str()?;
  let has_bad_syntax = raw_path.starts_with('/') || raw_path.contains('\\');
  let resolved_path = if has_bad_syntax {
    None
  } else {
    vfs.find_file(raw_path).filter(|path| is_dictionary_file(path.as_str()))
  };
  if resolved_path.is_none() {
    push_spanned_diagnostic(
      config_path,
      line_at_oxc_span(raw, path_literal.span),
      "cspell-dictionary-parity",
      format!(
        "Dictionary definition '{name}' points to missing or non-standard path '{raw_path}'; expected an existing relative POSIX `tools/dictionaries/*.txt` file."
      ),
      diagnostics,
    );
  }
  Some(DictionaryDefinitionInfo { name, name_span, name_line, resolved_path })
}

fn record_dictionary_definition<'a>(
  config_path: &RepoPath,
  info: DictionaryDefinitionInfo<'a>,
  tracker: &mut DictionaryDefinitionTracker<'a>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let site = (info.name_line, info.name_span);
  if let Some((previous, previous_line)) = &tracker.previous_name
    && info.name < *previous
  {
    push_spanned_diagnostic(
      config_path,
      site,
      RULE_CONFIG_SORTED,
      format!(
        "Unsorted `dictionaryDefinitions` entry '{}' after '{previous}' (line {previous_line}); sort definitions alphabetically by `name`.",
        info.name
      ),
      diagnostics,
    );
  } else {
    tracker.previous_name = Some((info.name.clone(), info.name_line));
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
  tracker.definitions.push(info);
}

fn check_global_dictionary_attachment(
  config_context: &CspellConfigContext<'_>,
  root_object: &ObjectExpression<'_>,
  definitions: &[DictionaryDefinitionInfo<'_>],
  custom_names: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let config_path = config_context.source_context.path;
  let raw = config_context.source_context.source;
  let mut root_dictionaries = BTreeSet::new();
  if let Some(Expression::ArrayExpression(array_expression)) =
    find_object_property(root_object, "dictionaries")
  {
    for member in &array_expression.elements {
      if let Some(Expression::StringLiteral(literal)) = member.as_expression()
        && let Some(dictionary_name) = literal.value.as_str()
      {
        if let Some(negated) = dictionary_name.strip_prefix('!') {
          let target_name = negated.trim_start_matches('!');
          if !target_name.is_empty() && custom_names.contains(target_name) {
            push_spanned_diagnostic(
              config_path,
              line_at_oxc_span(raw, literal.span),
              "cspell-dictionary-parity",
              format!(
                "Custom dictionary '{target_name}' must be attached globally in root `.cspell.json` `dictionaries`, not negated ('{dictionary_name}')."
              ),
              diagnostics,
            );
          }
        } else {
          root_dictionaries.insert(dictionary_name);
        }
      }
    }
  }
  for definition in definitions {
    if !root_dictionaries.contains(definition.name.as_str()) {
      push_spanned_diagnostic(
        config_path,
        (definition.name_line, definition.name_span),
        "cspell-dictionary-parity",
        format!(
          "Custom dictionary '{}' must be attached globally in root `.cspell.json` `dictionaries`.",
          definition.name
        ),
        diagnostics,
      );
    }
  }
}

fn check_scoped_settings_and_overrides(
  config_context: &CspellConfigContext<'_>,
  root_object: &ObjectExpression<'_>,
  custom_names: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let config_path = config_context.source_context.path;
  let source = config_context.source_context.source;
  if let Some(Expression::ArrayExpression(lang_array)) =
    find_object_property(root_object, "languageSettings")
  {
    let mut previous_lang_id: Option<(String, usize)> = None;
    for (i, member) in lang_array.elements.iter().enumerate() {
      let Some(Expression::ObjectExpression(entry_object)) = member.as_expression() else {
        continue;
      };
      let scope_label = format!("languageSettings[{i}]");
      check_forbidden_inline_word_lists(
        config_path,
        source,
        entry_object,
        &scope_label,
        diagnostics,
      );
      if let Some(Expression::StringLiteral(lang_literal)) =
        find_object_property(entry_object, "languageId")
        && let Some(raw_lang_id) = lang_literal.value.as_str()
      {
        let lang_id = raw_lang_id.to_owned();
        let site = line_at_oxc_span(source, lang_literal.span);
        if let Some((previous, previous_line)) = &previous_lang_id
          && lang_id < *previous
        {
          push_spanned_diagnostic(
            config_path,
            site,
            RULE_CONFIG_SORTED,
            format!(
              "Unsorted `languageSettings` entry '{lang_id}' after '{previous}' (line {previous_line}); sort entries alphabetically by `languageId`."
            ),
            diagnostics,
          );
        } else {
          previous_lang_id = Some((lang_id, site.0));
        }
      }
      check_scoped_dictionaries_property(
        config_context,
        entry_object,
        &scope_label,
        custom_names,
        diagnostics,
      );
    }
  }

  if let Some(Expression::ArrayExpression(overrides_array)) =
    find_object_property(root_object, "overrides")
  {
    for (i, member) in overrides_array.elements.iter().enumerate() {
      let Some(Expression::ObjectExpression(entry_object)) = member.as_expression() else {
        continue;
      };
      let scope_label = format!("overrides[{i}]");
      check_forbidden_inline_word_lists(
        config_path,
        source,
        entry_object,
        &scope_label,
        diagnostics,
      );
      check_scoped_dictionaries_property(
        config_context,
        entry_object,
        &scope_label,
        custom_names,
        diagnostics,
      );
    }
  }
}

fn check_scoped_dictionaries_property(
  config_context: &CspellConfigContext<'_>,
  entry_object: &ObjectExpression<'_>,
  scope_label: &str,
  custom_names: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(Expression::ArrayExpression(dictionary_array)) =
    find_object_property(entry_object, "dictionaries")
  else {
    return;
  };
  let array_label = format!("{scope_label}.dictionaries");
  let full_label = format!(".cspell.json` `{array_label}");
  check_jsonc_string_array_sorted(
    config_context.source_context,
    config_context.comments,
    dictionary_array,
    &full_label,
    diagnostics,
  );

  for member in &dictionary_array.elements {
    let Some(Expression::StringLiteral(literal)) = member.as_expression() else {
      continue;
    };
    let Some(entry_name) = literal.value.as_str() else {
      continue;
    };
    let target_name = entry_name.trim_start_matches('!');
    if !target_name.is_empty() && custom_names.contains(target_name) {
      push_spanned_diagnostic(
        config_context.source_context.path,
        line_at_oxc_span(config_context.source_context.source, literal.span),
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
  object: &ObjectExpression<'_>,
  scope_label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for forbidden in ["words", "ignoreWords"] {
    if let Some((key_span, _)) = find_object_property_with_key_span(object, forbidden) {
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
