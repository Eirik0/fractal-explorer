//! Portable `doc-path-parity` verifier validating repo-rooted inline-code path references across
//! governed Markdown documentation (`AGENTS.md`, `README.md`, `.agents/`, and `docs/`).

use std::collections::BTreeSet;
use std::path::Path;

use pulldown_cmark::{Event, Options, Parser as MdParser, Tag, TagEnd};

use crate::config::{TarskiConfig, is_governed_markdown, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, LintError, RepoPath};
use crate::vfs::{IGNORED_WALK_DIRS, RepoVfs};

pub(super) fn check_doc_path_parity(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let top_dirs = collect_repo_top_dirs(vfs);
  if top_dirs.is_empty() {
    return Ok(());
  }
  let proofs_prefix = cfg.proofs.dir_prefix();
  for rel in vfs.files() {
    if is_doc_path_checked_markdown(rel, &cfg.general.agents_md_path, &proofs_prefix) {
      check_single_markdown_paths(vfs, rel, &top_dirs, diags)?;
    }
  }
  Ok(())
}

pub(super) fn check_doc_path_parity_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let proofs_prefix = cfg.proofs.dir_prefix();
  if !is_doc_path_checked_markdown(rel, &cfg.general.agents_md_path, &proofs_prefix) {
    return Ok(());
  }
  let top_dirs = collect_repo_top_dirs(vfs);
  if top_dirs.is_empty() {
    return Ok(());
  }
  check_single_markdown_paths(vfs, rel, &top_dirs, diags)
}

fn collect_repo_top_dirs(vfs: &RepoVfs) -> BTreeSet<&str> {
  let mut roots = BTreeSet::new();
  for rel in vfs.files() {
    if let Some((first, _)) = rel.as_str().split_once('/')
      && !first.is_empty()
    {
      roots.insert(first);
    }
  }
  roots
}

fn is_doc_path_checked_markdown(
  rel: &RepoPath,
  agents_md_path: &RepoPath,
  proofs_prefix: &str,
) -> bool {
  let rel_str = rel.as_str();
  let file_name = Path::new(rel_str).file_name().and_then(|n| n.to_str()).unwrap_or_default();
  if file_name == "backlog.md" {
    return false;
  }
  rel == agents_md_path || is_governed_markdown(rel_str, proofs_prefix)
}

fn check_single_markdown_paths(
  vfs: &RepoVfs,
  rel: &RepoPath,
  top_dirs: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let content = vfs.read_utf8(rel)?;
  let is_roadmap =
    Path::new(rel.as_str()).file_name().and_then(|n| n.to_str()).is_some_and(|n| n == "roadmap.md");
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
        check_inline_code_span(vfs, (rel, content), range, top_dirs, diags);
      }
      _ => {}
    }
  }
  Ok(())
}

fn check_inline_code_span(
  vfs: &RepoVfs,
  doc: (&RepoPath, &str),
  raw_range: std::ops::Range<usize>,
  top_dirs: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) {
  let (rel, content) = doc;
  let Some((inner_start, inner_text)) = unwrap_backtick_slice(content, raw_range) else {
    return;
  };
  for (tok_rel_start, tok_rel_end) in split_code_tokens(inner_text) {
    let raw_tok = &inner_text[tok_rel_start..tok_rel_end];
    let Some((trim_rel_start, trim_rel_end, cleaned)) = trim_token_delimiters(raw_tok) else {
      continue;
    };
    let abs_start = inner_start + tok_rel_start + trim_rel_start;
    let abs_end = inner_start + tok_rel_start + trim_rel_end;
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
        let diag = Diagnostic::error(
          rel,
          line,
          "doc-path-parity",
          format!(
            "Referenced repository path '{expanded}' does not exist in the repository; update or remove the stale doc reference."
          ),
        )
        .with_span(ByteSpan::new(abs_start, abs_end));
        diags.push(diag);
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
  let mut tok_start: Option<usize> = None;

  for (idx, ch) in text.char_indices() {
    match ch {
      '{' => {
        if tok_start.is_none() {
          tok_start = Some(idx);
        }
        brace_depth += 1;
      }
      '}' => {
        brace_depth = brace_depth.saturating_sub(1);
        if tok_start.is_none() {
          tok_start = Some(idx);
        }
      }
      c if brace_depth == 0
        && (c.is_whitespace()
          || matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';' | '|')) =>
      {
        if let Some(start) = tok_start.take() {
          tokens.push((start, idx));
        }
      }
      _ => {
        if tok_start.is_none() {
          tok_start = Some(idx);
        }
      }
    }
  }
  if let Some(start) = tok_start {
    tokens.push((start, text.len()));
  }
  tokens
}

fn trim_token_delimiters(raw: &str) -> Option<(usize, usize, &str)> {
  let mut start = 0usize;
  let mut end = raw.len();
  while start < end {
    let ch = raw[start..end].chars().next()?;
    if ch == '<' {
      start += ch.len_utf8();
    } else {
      break;
    }
  }
  while start < end {
    let ch = raw[start..end].chars().next_back()?;
    if matches!(ch, '>' | ':') || (ch == '.' && !raw[start..end].ends_with("..")) {
      end -= ch.len_utf8();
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
  let without_sym = without_anchor.split("::").next().unwrap_or(without_anchor);
  let stripped = strip_line_col_suffix(without_sym);
  let (first, rest) = stripped.split_once('/')?;
  if rest.is_empty() || !top_dirs.contains(first) {
    return None;
  }
  Some(stripped)
}

fn strip_line_col_suffix(candidate: &str) -> &str {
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
  let Some(rel_close) = candidate[open + 1..].find('}') else {
    return Vec::new();
  };
  let close = open + 1 + rel_close;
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
  path.split('/').any(|seg| seg.is_empty() || IGNORED_WALK_DIRS.contains(&seg))
}

#[cfg(test)]
#[path = "paths_test.rs"]
mod tests;
