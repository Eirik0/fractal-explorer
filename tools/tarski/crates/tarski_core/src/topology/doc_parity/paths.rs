//! Portable `doc-path-parity` verifier validating repo-rooted inline-code path references across
//! governed Markdown documentation (`AGENTS.md`, `README.md`, `.agents/`, and `docs/`).

use std::collections::BTreeSet;

use pulldown_cmark::{Event, Options, Parser as MdParser, Tag, TagEnd};

use crate::config::{TarskiConfig, is_governed_markdown, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError};
use crate::vfs::{IGNORED_WALK_DIRS, RepoVfs};

pub(super) fn check_doc_path_parity(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let top_dirs = collect_repo_top_dirs(vfs);
  if top_dirs.is_empty() {
    return Ok(());
  }
  let proofs_prefix = config.proofs.dir_prefix();
  for path in vfs.files() {
    if is_doc_path_checked_markdown(path, &config.general.agents_md_path, &proofs_prefix) {
      check_single_markdown_paths(vfs, path, &top_dirs, diagnostics)?;
    }
  }
  Ok(())
}

pub(super) fn check_doc_path_parity_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let proofs_prefix = config.proofs.dir_prefix();
  if !is_doc_path_checked_markdown(path, &config.general.agents_md_path, &proofs_prefix) {
    return Ok(());
  }
  let top_dirs = collect_repo_top_dirs(vfs);
  if top_dirs.is_empty() {
    return Ok(());
  }
  check_single_markdown_paths(vfs, path, &top_dirs, diagnostics)
}

fn collect_repo_top_dirs(vfs: &RepoVfs) -> BTreeSet<&str> {
  let mut roots = BTreeSet::new();
  for path in vfs.files() {
    if let Some((first, _)) = path.as_str().split_once('/')
      && !first.is_empty()
    {
      roots.insert(first);
    }
  }
  roots
}

fn is_doc_path_checked_markdown(
  path: &RepoPath,
  agents_md_path: &RepoPath,
  proofs_prefix: &str,
) -> bool {
  if path.file_name() == "backlog.md" {
    return false;
  }
  path == agents_md_path || is_governed_markdown(path.as_str(), proofs_prefix)
}

fn check_single_markdown_paths(
  vfs: &RepoVfs,
  path: &RepoPath,
  top_dirs: &BTreeSet<&str>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let content = vfs.read_utf8(path)?;
  let is_roadmap = path.file_name() == "roadmap.md";
  let mut in_code_block = false;
  let mut unchecked_stack: Vec<bool> = Vec::new();

  for (event, range) in MdParser::new_ext(content, Options::all()).into_offset_iter() {
    match event {
      Event::Start(Tag::CodeBlock(_)) => in_code_block = true,
      Event::End(TagEnd::CodeBlock) => in_code_block = false,
      Event::Start(Tag::Item) => unchecked_stack.push(false),
      Event::End(TagEnd::Item) => {
        let _ = unchecked_stack.pop();
      }
      Event::TaskListMarker(checked) => {
        if !checked && let Some(top) = unchecked_stack.last_mut() {
          *top = true;
        }
      }
      Event::Code(_) if !in_code_block => {
        if is_roadmap && unchecked_stack.iter().any(|&u| u) {
          continue;
        }
        check_inline_code_span(vfs, (path, content), range, top_dirs, diagnostics);
      }
      _ => {}
    }
  }
  Ok(())
}

fn check_inline_code_span(
  vfs: &RepoVfs,
  document: (&RepoPath, &str),
  raw_range: std::ops::Range<usize>,
  top_dirs: &BTreeSet<&str>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (path, content) = document;
  let Some((inner_start, inner_text)) = unwrap_backtick_slice(content, raw_range) else {
    return;
  };
  for (token_relative_start, token_relative_end) in split_code_tokens(inner_text) {
    let raw_token = &inner_text[token_relative_start..token_relative_end];
    let Some((trim_relative_start, trim_relative_end, cleaned)) = trim_token_delimiters(raw_token)
    else {
      continue;
    };
    let abs_start = inner_start + token_relative_start + trim_relative_start;
    let abs_end = inner_start + token_relative_start + trim_relative_end;
    let Some(candidate) = normalize_repo_path_candidate(cleaned, top_dirs) else {
      continue;
    };
    for expanded in expand_single_brace_group(candidate) {
      let trimmed = expanded.trim_end_matches('/');
      if trimmed.is_empty() || contains_ignored_or_empty_segment(trimmed) {
        continue;
      }
      if !vfs.exists(trimmed) {
        let line = line_number_at_offset(content, abs_start);
        let diagnostic = Diagnostic::error(
          path,
          line,
          "doc-path-parity",
          format!(
            "Referenced repository path '{expanded}' does not exist in the repository; update or remove the stale doc reference."
          ),
        )
        .with_span(ByteSpan::new(abs_start, abs_end));
        diagnostics.push(diagnostic);
      }
    }
  }
}

fn unwrap_backtick_slice(
  content: &str,
  raw_range: std::ops::Range<usize>,
) -> Option<(usize, &str)> {
  let slice = content.get(raw_range.clone())?;
  let leading = slice.bytes().take_while(|&b| b == b'`').count();
  let trailing = slice.bytes().rev().take_while(|&b| b == b'`').count();
  if leading == 0 || leading + trailing > slice.len() {
    return None;
  }
  let inner_start = raw_range.start + leading;
  let inner_end = raw_range.end - trailing;
  let inner = content.get(inner_start..inner_end)?;
  Some((inner_start, inner))
}

fn split_code_tokens(text: &str) -> Vec<(usize, usize)> {
  let mut tokens = Vec::new();
  let mut brace_depth = 0usize;
  let mut token_start: Option<usize> = None;

  for (index, character) in text.char_indices() {
    match character {
      '{' => {
        if token_start.is_none() {
          token_start = Some(index);
        }
        brace_depth += 1;
      }
      '}' => {
        brace_depth = brace_depth.saturating_sub(1);
        if token_start.is_none() {
          token_start = Some(index);
        }
      }
      c if brace_depth == 0
        && (c.is_whitespace()
          || matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';' | '|')) =>
      {
        if let Some(start) = token_start.take() {
          tokens.push((start, index));
        }
      }
      _ => {
        if token_start.is_none() {
          token_start = Some(index);
        }
      }
    }
  }
  if let Some(start) = token_start {
    tokens.push((start, text.len()));
  }
  tokens
}

fn trim_token_delimiters(raw: &str) -> Option<(usize, usize, &str)> {
  let mut start = 0usize;
  let mut end = raw.len();
  while start < end {
    let character = raw[start..end].chars().next()?;
    if character == '<' {
      start += character.len_utf8();
    } else {
      break;
    }
  }
  while start < end {
    let character = raw[start..end].chars().next_back()?;
    if matches!(character, '>' | ':') || (character == '.' && !raw[start..end].ends_with("..")) {
      end -= character.len_utf8();
    } else {
      break;
    }
  }
  if start >= end {
    return None;
  }
  Some((start, end, &raw[start..end]))
}

fn normalize_repo_path_candidate<'a>(raw: &'a str, top_dirs: &BTreeSet<&str>) -> Option<&'a str> {
  if raw.contains("://")
    || raw.starts_with("mailto:")
    || raw.starts_with('-')
    || raw.contains(['*', '?', '<', '>', '=', '@', '\\', '~'])
    || raw.contains("..")
  {
    return None;
  }
  let without_self_repo = raw.strip_prefix("$/").unwrap_or(raw);
  if without_self_repo.contains('$') {
    return None;
  }
  let without_anchor = without_self_repo.split('#').next().unwrap_or(without_self_repo);
  let without_symbol = without_anchor.split("::").next().unwrap_or(without_anchor);
  let stripped = strip_line_column_suffix(without_symbol);
  let (first, rest) = stripped.split_once('/')?;
  if rest.is_empty() || !top_dirs.contains(first) {
    return None;
  }
  Some(stripped)
}

fn strip_line_column_suffix(candidate: &str) -> &str {
  let mut current = candidate;
  while let Some((prefix, suffix)) = current.rsplit_once(':') {
    let is_line_or_range = !suffix.is_empty()
      && suffix.bytes().all(|b| b.is_ascii_digit() || b == b'-')
      && suffix.bytes().any(|b| b.is_ascii_digit());
    if is_line_or_range {
      current = prefix;
    } else {
      break;
    }
  }
  current
}

fn expand_single_brace_group(candidate: &str) -> Vec<String> {
  let Some(open) = candidate.find('{') else {
    return if candidate.contains('}') { Vec::new() } else { vec![candidate.to_owned()] };
  };
  let Some(relative_close) = candidate[open + 1..].find('}') else {
    return Vec::new();
  };
  let close = open + 1 + relative_close;
  let prefix = &candidate[..open];
  let middle = &candidate[open + 1..close];
  let suffix = &candidate[close + 1..];
  if !middle.contains(',') || middle.contains(['{', '}']) || suffix.contains(['{', '}']) {
    return Vec::new();
  }
  middle
    .split(',')
    .map(str::trim)
    .filter(|alt| !alt.is_empty())
    .map(|alt| format!("{prefix}{alt}{suffix}"))
    .collect()
}

fn contains_ignored_or_empty_segment(path: &str) -> bool {
  path.split('/').any(|segment| segment.is_empty() || IGNORED_WALK_DIRS.contains(&segment))
}

#[cfg(test)]
#[path = "paths_test.rs"]
mod tests;
