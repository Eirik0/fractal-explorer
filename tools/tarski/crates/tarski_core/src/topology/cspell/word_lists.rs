//! Plain-text `tools/dictionaries/*.txt` format, alphabetical ordering, cross-dictionary
//! deduplication, and deterministic `TextEdit` sorting.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use super::super::config_fix::{RULE_CONFIG_SORTED, emit_pending_violations};
use crate::config::has_extension;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError, TextEdit};
use crate::rules::text_fix::{LineIndex, PendingViolation, SourceLineContext, detect_newline};
use crate::vfs::RepoVfs;

pub(crate) const DICTIONARIES_DIR_PREFIX: &str = "tools/dictionaries/";
pub(crate) const DICTIONARY_FILE_EXTENSION: &str = "txt";

pub(super) fn is_dictionary_file(path: &str) -> bool {
  path.starts_with(DICTIONARIES_DIR_PREFIX) && has_extension(path, DICTIONARY_FILE_EXTENSION)
}

pub(super) fn check_dictionary_word_lists(
  vfs: &RepoVfs,
  dictionary_files: &[&RepoPath],
  target_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let mut decoded_files: Vec<(&RepoPath, &str)> = Vec::with_capacity(dictionary_files.len());
  let mut word_owners: BTreeMap<&str, WordOwners<'_>> = BTreeMap::new();

  for &path in dictionary_files {
    let raw = vfs.read_utf8(path)?;
    decoded_files.push((path, raw));
    for line in raw.lines() {
      if is_lowercase_ascii_word(line) {
        record_word_owner(&mut word_owners, line, path);
      }
    }
  }

  if let Some(target) = target_file {
    if let Some(&(_, raw)) = decoded_files.iter().find(|&&(path, _)| path == target) {
      check_single_dictionary_file(target, raw, &word_owners, diagnostics);
    }
  } else {
    for &(path, raw) in &decoded_files {
      check_single_dictionary_file(path, raw, &word_owners, diagnostics);
    }
  }
  Ok(())
}

enum WordOwners<'a> {
  Single(&'a RepoPath),
  Multiple(Vec<&'a RepoPath>),
}

fn record_word_owner<'a>(
  word_owners: &mut BTreeMap<&'a str, WordOwners<'a>>,
  word: &'a str,
  path: &'a RepoPath,
) {
  match word_owners.get_mut(word) {
    None => {
      word_owners.insert(word, WordOwners::Single(path));
    }
    Some(entry) => match entry {
      WordOwners::Single(first) if *first != path => {
        *entry = WordOwners::Multiple(vec![*first, path]);
      }
      WordOwners::Multiple(owners) if owners.last().copied() != Some(path) => {
        owners.push(path);
      }
      WordOwners::Single(_) | WordOwners::Multiple(_) => {}
    },
  }
}

fn check_single_dictionary_file(
  path: &RepoPath,
  raw: &str,
  word_owners: &BTreeMap<&str, WordOwners<'_>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let lines = LineIndex::new(raw);
  let context = SourceLineContext { path, source: raw, lines: &lines };
  let mut previous: Option<(&str, usize)> = None;
  let mut valid_words: BTreeSet<&str> = BTreeSet::new();
  let mut intra_violations: Vec<PendingViolation> = Vec::new();
  let mut has_format_error = false;

  for line_no in 1..=lines.line_count() {
    if line_no == lines.line_count() && lines.line_start(line_no) == raw.len() {
      continue;
    }
    let Some((word, word_span)) = validate_dictionary_line(&context, line_no, diagnostics) else {
      has_format_error = true;
      continue;
    };

    valid_words.insert(word);
    record_intra_dictionary_order(
      path.as_str(),
      (word, line_no, word_span),
      &mut previous,
      &mut intra_violations,
    );

    if let Some(WordOwners::Multiple(owners)) = word_owners.get(word) {
      let peers: Vec<String> =
        owners.iter().copied().filter(|&owner| owner != path).map(|p| format!("`{p}`")).collect();
      if !peers.is_empty() {
        diagnostics.push(
          Diagnostic::error(
            path,
            line_no,
            RULE_CONFIG_SORTED,
            format!("Duplicate dictionary entry '{word}' also declared in {}.", peers.join(", ")),
          )
          .with_span(word_span),
        );
      }
    }
  }

  if !intra_violations.is_empty() {
    let edits = if has_format_error {
      Vec::new()
    } else {
      build_dictionary_sort_edits(path, raw, &valid_words)
    };
    emit_pending_violations(path, intra_violations, &edits, diagnostics);
  }
}

fn validate_dictionary_line<'a>(
  context: &SourceLineContext<'a>,
  line_no: usize,
  diagnostics: &mut Vec<Diagnostic>,
) -> Option<(&'a str, ByteSpan)> {
  let line_text = context.lines.line_text(context.source, line_no);
  let trimmed = line_text.trim();
  let full_span = ByteSpan::new(
    context.lines.line_start(line_no),
    context.lines.line_content_end(context.source, line_no),
  );
  if trimmed.is_empty() {
    diagnostics.push(
      Diagnostic::error(
        context.path,
        line_no,
        "cspell-dictionary-format",
        format!(
          "Blank line in `{}`; dictionary files must list one `[a-z]+` word per line.",
          context.path
        ),
      )
      .with_span(full_span),
    );
    return None;
  }
  if line_text != trimmed || !is_lowercase_ascii_word(trimmed) {
    diagnostics.push(
      Diagnostic::error(
        context.path,
        line_no,
        "cspell-dictionary-format",
        format!(
          "Invalid dictionary entry '{trimmed}' in `{}`; entries must be single lowercase `[a-z]+` words without whitespace, comments, digits, or punctuation.",
          context.path
        ),
      )
      .with_span(full_span),
    );
    return None;
  }
  Some((trimmed, full_span))
}

fn record_intra_dictionary_order<'a>(
  path: &str,
  entry: (&'a str, usize, ByteSpan),
  previous: &mut Option<(&'a str, usize)>,
  intra_violations: &mut Vec<PendingViolation>,
) {
  let (word, line_no, word_span) = entry;
  if let Some((previous_word, previous_line)) = *previous {
    match word.cmp(previous_word) {
      Ordering::Equal => {
        intra_violations.push(PendingViolation {
          line: line_no,
          span: Some(word_span),
          message: format!(
            "Duplicate dictionary entry '{word}' after line {previous_line} in `{path}`."
          ),
        });
      }
      Ordering::Less => {
        intra_violations.push(PendingViolation {
          line: line_no,
          span: Some(word_span),
          message: format!(
            "Unsorted dictionary entry '{word}' after '{previous_word}' (line {previous_line}) in `{path}`; sort dictionary words alphabetically."
          ),
        });
      }
      Ordering::Greater => {
        *previous = Some((word, line_no));
      }
    }
  } else {
    *previous = Some((word, line_no));
  }
}

fn is_lowercase_ascii_word(word: &str) -> bool {
  !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase())
}

fn build_dictionary_sort_edits(
  path: &RepoPath,
  raw: &str,
  words: &BTreeSet<&str>,
) -> Vec<TextEdit> {
  if words.is_empty() {
    return Vec::new();
  }
  let newline = detect_newline(raw);
  let mut sorted = String::with_capacity(raw.len());
  for (i, word) in words.iter().enumerate() {
    if i > 0 {
      sorted.push_str(newline);
    }
    sorted.push_str(word);
  }
  if raw.ends_with('\n') {
    sorted.push_str(newline);
  }
  if raw == sorted {
    return Vec::new();
  }
  vec![TextEdit::new(path, 0, raw.len(), sorted)]
}
