//! Deterministic `cspell` dictionary and `.cspell.json` hygiene verifier (`config-sorted`,
//! `cspell-dictionary-format`, and `cspell-dictionary-parity`) across batch and LSP single-file
//! entrypoints.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::{ArrayExpression, Expression, ObjectExpression, Statement};
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};

use super::config_fix::{
  JSONC_WRAP_PREFIX,
  JsoncArrayElemSpan,
  build_dictionary_sort_edits,
  build_jsonc_string_array_edits,
  emit_pending_violations,
  find_object_prop,
  find_object_prop_with_key_span,
  line_at_oxc_span,
  shift_jsonc_comments,
  shift_oxc_span,
};
use crate::config::{has_ext, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, LintError, normalize_rel_path};
use crate::rules::text_fix::{LineIndex, PendingViolation, SourceLineCtx};
use crate::vfs::RepoVfs;

const CSPELL_CONFIG_NAME: &str = ".cspell.json";
const DICTIONARIES_DIR_PREFIX: &str = "tools/dictionaries/";

pub(super) fn check_cspell_and_dictionaries(
  vfs: &RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  run_cspell_checks(vfs, None, diagnostics)
}

pub(super) fn check_cspell_and_dictionaries_file(
  vfs: &RepoVfs,
  rel: &str,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if rel != CSPELL_CONFIG_NAME && !is_dictionary_file(rel) {
    return Ok(());
  }
  run_cspell_checks(vfs, Some(rel), diagnostics)
}

struct CspellConfigCtx<'a> {
  source_ctx: SourceLineCtx<'a>,
  comments: Vec<ByteSpan>,
}

struct DictionaryDefInfo {
  name: String,
  name_span: Option<ByteSpan>,
  name_line: usize,
  norm_path: String,
}

#[derive(Default)]
struct DictionaryDefTracker {
  prev_name: Option<(String, usize)>,
  seen_names: BTreeSet<String>,
  seen_paths: BTreeSet<String>,
  defs: Vec<DictionaryDefInfo>,
}

fn run_cspell_checks(
  vfs: &RepoVfs,
  target_file: Option<&str>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let dictionary_files: Vec<&str> =
    vfs.files().iter().map(AsRef::as_ref).filter(|rel| is_dictionary_file(rel)).collect();

  if target_file.is_none_or(is_dictionary_file) {
    check_dictionary_word_lists(vfs, &dictionary_files, target_file, diagnostics)?;
  }

  if vfs.is_file(CSPELL_CONFIG_NAME)
    && target_file.is_none_or(|target| target == CSPELL_CONFIG_NAME)
  {
    let raw = vfs.read_utf8(CSPELL_CONFIG_NAME)?;
    check_cspell_config(raw, vfs, &dictionary_files, diagnostics)?;
  }
  Ok(())
}

fn check_dictionary_word_lists(
  vfs: &RepoVfs,
  dictionary_files: &[&str],
  target_file: Option<&str>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let mut word_owners: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
  for &rel in dictionary_files {
    let raw = vfs.read_utf8(rel)?;
    for line in raw.lines() {
      if is_lowercase_ascii_word(line) {
        let owners = word_owners.entry(line).or_default();
        if owners.last().copied() != Some(rel) {
          owners.push(rel);
        }
      }
    }
  }

  if let Some(target) = target_file {
    if vfs.is_file(target) {
      let raw = vfs.read_utf8(target)?;
      check_single_dictionary_file(target, raw, &word_owners, diagnostics);
    }
  } else {
    for &rel in dictionary_files {
      let raw = vfs.read_utf8(rel)?;
      check_single_dictionary_file(rel, raw, &word_owners, diagnostics);
    }
  }
  Ok(())
}

fn check_single_dictionary_file(
  rel: &str,
  raw: &str,
  word_owners: &BTreeMap<&str, Vec<&str>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let lines = LineIndex::new(raw);
  let ctx = SourceLineCtx { rel, source: raw, lines: &lines };
  let mut prev: Option<(&str, usize)> = None;
  let mut valid_words: BTreeSet<&str> = BTreeSet::new();
  let mut intra_violations: Vec<PendingViolation> = Vec::new();
  let mut has_format_error = false;

  for line_no in 1..=lines.line_count() {
    if line_no == lines.line_count() && lines.line_start(line_no) == raw.len() {
      continue;
    }
    let Some((word, word_span)) = validate_dictionary_line(&ctx, line_no, diagnostics) else {
      has_format_error = true;
      continue;
    };

    valid_words.insert(word);
    record_intra_dictionary_order(
      rel,
      (word, line_no, word_span),
      &mut prev,
      &mut intra_violations,
    );

    if let Some(owners) = word_owners.get(word)
      && owners.iter().any(|&owner| owner != rel)
    {
      let peers: Vec<String> =
        owners.iter().copied().filter(|&owner| owner != rel).map(|p| format!("`{p}`")).collect();
      diagnostics.push(
        Diagnostic::error(
          rel,
          line_no,
          "config-sorted",
          format!("Duplicate dictionary entry '{word}' also declared in {}.", peers.join(", ")),
        )
        .with_span(word_span),
      );
    }
  }

  if !intra_violations.is_empty() {
    let edits = if has_format_error {
      Vec::new()
    } else {
      build_dictionary_sort_edits(rel, raw, &valid_words)
    };
    emit_pending_violations(rel, intra_violations, &edits, diagnostics);
  }
}

fn validate_dictionary_line<'a>(
  ctx: &SourceLineCtx<'a>,
  line_no: usize,
  diagnostics: &mut Vec<Diagnostic>,
) -> Option<(&'a str, ByteSpan)> {
  let line_text = ctx.lines.line_text(ctx.source, line_no);
  let trimmed = line_text.trim();
  let full_span =
    ByteSpan::new(ctx.lines.line_start(line_no), ctx.lines.line_content_end(ctx.source, line_no));
  if trimmed.is_empty() {
    diagnostics.push(
      Diagnostic::error(
        ctx.rel,
        line_no,
        "cspell-dictionary-format",
        format!(
          "Blank line in `{}`; dictionary files must list one `[a-z]+` word per line.",
          ctx.rel
        ),
      )
      .with_span(full_span),
    );
    return None;
  }
  if line_text != trimmed || !is_lowercase_ascii_word(trimmed) {
    diagnostics.push(
      Diagnostic::error(
        ctx.rel,
        line_no,
        "cspell-dictionary-format",
        format!(
          "Invalid dictionary entry '{trimmed}' in `{}`; entries must be single lowercase `[a-z]+` words without whitespace, comments, digits, or punctuation.",
          ctx.rel
        ),
      )
      .with_span(full_span),
    );
    return None;
  }
  Some((trimmed, full_span))
}

fn record_intra_dictionary_order<'a>(
  rel: &str,
  entry: (&'a str, usize, ByteSpan),
  prev: &mut Option<(&'a str, usize)>,
  intra_violations: &mut Vec<PendingViolation>,
) {
  let (word, line_no, word_span) = entry;
  if let Some((prev_word, prev_line)) = *prev {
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
        *prev = Some((word, line_no));
      }
    }
  } else {
    *prev = Some((word, line_no));
  }
}

fn is_lowercase_ascii_word(word: &str) -> bool {
  !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase())
}

fn check_cspell_config(
  raw: &str,
  vfs: &RepoVfs,
  dictionary_files: &[&str],
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let wrapped = format!("{JSONC_WRAP_PREFIX}{raw}\n;");
  let allocator = Allocator::default();
  let parsed = OxcParser::new(&allocator, &wrapped, SourceType::ts()).parse();
  if let Some(err) = parsed.diagnostics.first() {
    return Err(LintError::Parse { path: CSPELL_CONFIG_NAME.to_owned(), message: err.to_string() });
  }
  let Some(Statement::VariableDeclaration(var_decl)) = parsed.program.body.first() else {
    return Ok(());
  };
  let Some(Expression::ObjectExpression(root_obj)) =
    var_decl.declarations.first().and_then(|decl| decl.init.as_ref())
  else {
    return Ok(());
  };

  let lines = LineIndex::new(raw);
  let cfg_ctx = CspellConfigCtx {
    source_ctx: SourceLineCtx { rel: CSPELL_CONFIG_NAME, source: raw, lines: &lines },
    comments: shift_jsonc_comments(raw, &parsed.program.comments),
  };

  check_forbidden_inline_word_lists(raw, root_obj, "root", diagnostics);
  for root_array_key in ["dictionaries", "flagWords", "ignorePaths", "ignoreRegExpList"] {
    if let Some(Expression::ArrayExpression(array_expr)) =
      find_object_prop(root_obj, root_array_key)
    {
      check_jsonc_string_array_sorted(&cfg_ctx, array_expr, root_array_key, diagnostics);
    }
  }

  let defs =
    collect_and_check_dictionary_definitions(raw, root_obj, vfs, dictionary_files, diagnostics);
  let custom_names: BTreeSet<&str> = defs.iter().map(|def| def.name.as_str()).collect();

  check_global_dictionary_attachment(root_obj, &defs, diagnostics);
  check_scoped_settings_and_overrides(&cfg_ctx, root_obj, &custom_names, diagnostics);
  Ok(())
}

fn collect_and_check_dictionary_definitions(
  raw: &str,
  root_obj: &ObjectExpression<'_>,
  vfs: &RepoVfs,
  dictionary_files: &[&str],
  diagnostics: &mut Vec<Diagnostic>,
) -> Vec<DictionaryDefInfo> {
  let Some((defs_key_span, defs_expr)) =
    find_object_prop_with_key_span(root_obj, "dictionaryDefinitions")
  else {
    for &dict_rel in dictionary_files {
      diagnostics.push(Diagnostic::error(
        CSPELL_CONFIG_NAME,
        1,
        "cspell-dictionary-parity",
        format!(
          "Unregistered dictionary file `{dict_rel}` is missing from `.cspell.json` `dictionaryDefinitions`."
        ),
      ));
    }
    return Vec::new();
  };
  let (defs_line, defs_span) = line_at_oxc_span(raw, defs_key_span);
  let Expression::ArrayExpression(defs_array) = defs_expr else {
    push_spanned_diagnostic(
      diagnostics,
      defs_line,
      defs_span,
      "cspell-dictionary-parity",
      "`dictionaryDefinitions` in `.cspell.json` must be an array of `{ name, path }` objects."
        .to_owned(),
    );
    return Vec::new();
  };

  let mut tracker = DictionaryDefTracker::default();

  for member in &defs_array.elements {
    let Some(Expression::ObjectExpression(def_obj)) = member.as_expression() else {
      let (elem_line, elem_span) = line_at_oxc_span(raw, member.span());
      push_spanned_diagnostic(
        diagnostics,
        elem_line,
        elem_span,
        "cspell-dictionary-parity",
        "Each `.cspell.json` `dictionaryDefinitions` entry must be a `{ name, path }` object."
          .to_owned(),
      );
      continue;
    };
    if let Some(info) = parse_single_dictionary_def(raw, def_obj, vfs, diagnostics) {
      record_dictionary_def(info, &mut tracker, diagnostics);
    }
  }

  for &dict_rel in dictionary_files {
    if !tracker.seen_paths.contains(dict_rel) {
      push_spanned_diagnostic(
        diagnostics,
        defs_line,
        defs_span,
        "cspell-dictionary-parity",
        format!(
          "Unregistered dictionary file `{dict_rel}` is missing from `.cspell.json` `dictionaryDefinitions`."
        ),
      );
    }
  }
  tracker.defs
}

fn parse_single_dictionary_def(
  raw: &str,
  def_obj: &ObjectExpression<'_>,
  vfs: &RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Option<DictionaryDefInfo> {
  let (Some(Expression::StringLiteral(name_lit)), Some(Expression::StringLiteral(path_lit))) =
    (find_object_prop(def_obj, "name"), find_object_prop(def_obj, "path"))
  else {
    let (line, span) = line_at_oxc_span(raw, def_obj.span);
    push_spanned_diagnostic(
      diagnostics,
      line,
      span,
      "cspell-dictionary-parity",
      "Each `.cspell.json` `dictionaryDefinitions` object must declare string `name` and `path`."
        .to_owned(),
    );
    return None;
  };

  let raw_name = name_lit.value.as_str()?;
  let (name_line, name_span) = line_at_oxc_span(raw, name_lit.span);
  if raw_name.is_empty() || raw_name.trim() != raw_name {
    push_spanned_diagnostic(
      diagnostics,
      name_line,
      name_span,
      "cspell-dictionary-parity",
      format!(
        "Invalid dictionary `name` '{raw_name}' in `.cspell.json` `dictionaryDefinitions`; names must be non-empty without leading or trailing whitespace."
      ),
    );
    return None;
  }

  let name = raw_name.to_owned();
  let raw_path = path_lit.value.as_str()?;
  let norm_path = normalize_rel_path(raw_path);
  if !is_dictionary_file(&norm_path) || !vfs.is_file(&norm_path) {
    let (path_line, path_span) = line_at_oxc_span(raw, path_lit.span);
    push_spanned_diagnostic(
      diagnostics,
      path_line,
      path_span,
      "cspell-dictionary-parity",
      format!(
        "Dictionary definition '{name}' points to missing or non-standard path '{raw_path}'; expected an existing `tools/dictionaries/*.txt` file."
      ),
    );
  }
  Some(DictionaryDefInfo { name, name_span, name_line, norm_path })
}

fn record_dictionary_def(
  info: DictionaryDefInfo,
  tracker: &mut DictionaryDefTracker,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if let Some((prev, prev_line)) = &tracker.prev_name
    && info.name < *prev
  {
    push_spanned_diagnostic(
      diagnostics,
      info.name_line,
      info.name_span,
      "config-sorted",
      format!(
        "Unsorted `dictionaryDefinitions` entry '{}' after '{prev}' (line {prev_line}); sort definitions alphabetically by `name`.",
        info.name
      ),
    );
  } else {
    tracker.prev_name = Some((info.name.clone(), info.name_line));
  }
  if !tracker.seen_names.insert(info.name.clone()) {
    push_spanned_diagnostic(
      diagnostics,
      info.name_line,
      info.name_span,
      "cspell-dictionary-parity",
      format!(
        "Duplicate dictionary name '{}' in `.cspell.json` `dictionaryDefinitions`.",
        info.name
      ),
    );
  }
  if !tracker.seen_paths.insert(info.norm_path.clone()) {
    push_spanned_diagnostic(
      diagnostics,
      info.name_line,
      info.name_span,
      "cspell-dictionary-parity",
      format!(
        "Duplicate dictionary path `{}` in `.cspell.json` `dictionaryDefinitions`.",
        info.norm_path
      ),
    );
  }
  tracker.defs.push(info);
}

fn check_global_dictionary_attachment(
  root_obj: &ObjectExpression<'_>,
  defs: &[DictionaryDefInfo],
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut root_dicts = BTreeSet::new();
  if let Some(Expression::ArrayExpression(array_expr)) = find_object_prop(root_obj, "dictionaries")
  {
    for member in &array_expr.elements {
      if let Some(Expression::StringLiteral(lit)) = member.as_expression()
        && let Some(dict_name) = lit.value.as_str()
      {
        root_dicts.insert(dict_name);
      }
    }
  }
  for def in defs {
    if !root_dicts.contains(def.name.as_str()) {
      push_spanned_diagnostic(
        diagnostics,
        def.name_line,
        def.name_span,
        "cspell-dictionary-parity",
        format!(
          "Custom dictionary '{}' must be attached globally in root `.cspell.json` `dictionaries`.",
          def.name
        ),
      );
    }
  }
}

fn check_scoped_settings_and_overrides(
  cfg_ctx: &CspellConfigCtx<'_>,
  root_obj: &ObjectExpression<'_>,
  custom_names: &BTreeSet<&str>,
  diagnostics: &mut Vec<Diagnostic>,
) {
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
      check_forbidden_inline_word_lists(source, entry_obj, &scope_label, diagnostics);
      if let Some(Expression::StringLiteral(lang_lit)) = find_object_prop(entry_obj, "languageId")
        && let Some(raw_lang_id) = lang_lit.value.as_str()
      {
        let lang_id = raw_lang_id.to_owned();
        let (line, span) = line_at_oxc_span(source, lang_lit.span);
        if let Some((prev, prev_line)) = &prev_lang_id
          && lang_id < *prev
        {
          push_spanned_diagnostic(
            diagnostics,
            line,
            span,
            "config-sorted",
            format!(
              "Unsorted `languageSettings` entry '{lang_id}' after '{prev}' (line {prev_line}); sort entries alphabetically by `languageId`."
            ),
          );
        } else {
          prev_lang_id = Some((lang_id, line));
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
      check_forbidden_inline_word_lists(source, entry_obj, &scope_label, diagnostics);
      check_scoped_dictionaries_prop(cfg_ctx, entry_obj, &scope_label, custom_names, diagnostics);
    }
  }
}

fn check_scoped_dictionaries_prop(
  cfg_ctx: &CspellConfigCtx<'_>,
  entry_obj: &ObjectExpression<'_>,
  scope_label: &str,
  custom_names: &BTreeSet<&str>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(Expression::ArrayExpression(dict_array)) = find_object_prop(entry_obj, "dictionaries")
  else {
    return;
  };
  let array_label = format!("{scope_label}.dictionaries");
  check_jsonc_string_array_sorted(cfg_ctx, dict_array, &array_label, diagnostics);

  for member in &dict_array.elements {
    let Some(Expression::StringLiteral(lit)) = member.as_expression() else {
      continue;
    };
    let Some(entry_name) = lit.value.as_str() else {
      continue;
    };
    let target_name = entry_name.trim_start_matches('!');
    if !target_name.is_empty() && custom_names.contains(target_name) {
      let (line, span) = line_at_oxc_span(cfg_ctx.source_ctx.source, lit.span);
      push_spanned_diagnostic(
        diagnostics,
        line,
        span,
        "cspell-dictionary-parity",
        format!(
          "Custom dictionary '{target_name}' must be attached globally in root `dictionaries`, not scoped or negated ('{entry_name}') inside `{array_label}`."
        ),
      );
    }
  }
}

fn check_forbidden_inline_word_lists(
  raw: &str,
  obj: &ObjectExpression<'_>,
  scope_label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for forbidden in ["words", "ignoreWords"] {
    if let Some((key_span, _)) = find_object_prop_with_key_span(obj, forbidden) {
      let (line, span) = line_at_oxc_span(raw, key_span);
      push_spanned_diagnostic(
        diagnostics,
        line,
        span,
        "cspell-dictionary-parity",
        format!(
          "Inline `{forbidden}` list in `.cspell.json` ({scope_label}) is forbidden; store domain vocabulary in `tools/dictionaries/*.txt`."
        ),
      );
    }
  }
}

fn check_jsonc_string_array_sorted(
  cfg_ctx: &CspellConfigCtx<'_>,
  array_expr: &ArrayExpression<'_>,
  label: &str,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let ctx = &cfg_ctx.source_ctx;
  let Some(array_span) = shift_oxc_span(ctx.source, array_expr.span) else {
    return;
  };
  let mut elements = Vec::with_capacity(array_expr.elements.len());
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
    let Some(elem_span) = shift_oxc_span(ctx.source, lit.span) else {
      can_fix = false;
      continue;
    };
    let Some(raw_val) = lit.value.as_str() else {
      can_fix = false;
      continue;
    };
    let line = line_number_at_offset(ctx.source, elem_span.start());
    if let Some(&first_line) = seen.get(raw_val) {
      has_duplicate = true;
      violations.push(PendingViolation {
        line,
        span: Some(elem_span),
        message: format!(
          "Duplicate entry '{raw_val}' after line {first_line} in `.cspell.json` `{label}`."
        ),
      });
    } else {
      seen.insert(raw_val, line);
      if let Some((prev_val, prev_line)) = prev {
        if raw_val < prev_val {
          violations.push(PendingViolation {
            line,
            span: Some(elem_span),
            message: format!(
              "Unsorted entry '{raw_val}' after '{prev_val}' (line {prev_line}) in `.cspell.json` `{label}`; sort string array entries alphabetically."
            ),
          });
        } else {
          prev = Some((raw_val, line));
        }
      } else {
        prev = Some((raw_val, line));
      }
    }
    elements.push(JsoncArrayElemSpan { value: raw_val.to_owned(), elem_span });
  }

  if violations.is_empty() {
    return;
  }
  let edits = if can_fix && !has_duplicate {
    build_jsonc_string_array_edits(ctx, array_span, &elements, &cfg_ctx.comments)
  } else {
    Vec::new()
  };
  emit_pending_violations(ctx.rel, violations, &edits, diagnostics);
}

fn is_dictionary_file(rel: &str) -> bool {
  rel.starts_with(DICTIONARIES_DIR_PREFIX) && has_ext(rel, "txt")
}

fn push_spanned_diagnostic(
  diagnostics: &mut Vec<Diagnostic>,
  line: usize,
  span: Option<ByteSpan>,
  rule: &'static str,
  message: String,
) {
  let mut diagnostic = Diagnostic::error(CSPELL_CONFIG_NAME, line, rule, message);
  if let Some(byte_span) = span {
    diagnostic = diagnostic.with_span(byte_span);
  }
  diagnostics.push(diagnostic);
}

#[cfg(test)]
#[path = "cspell_test.rs"]
mod tests;
