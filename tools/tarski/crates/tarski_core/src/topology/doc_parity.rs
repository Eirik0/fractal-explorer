//! `AGENTS.md` byte/LF budget, Markdown link, path, and `just` command parity gates.

mod paths;

use std::collections::{BTreeMap, BTreeSet};

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser as MdParser, Tag, TagEnd};

use crate::config::{
  TarskiConfig,
  has_extension,
  is_governed_markdown,
  line_number_at_offset,
  resolve_posix_join,
};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::rules::proofs::gfm_heading_slugs;
use crate::vfs::RepoVfs;

pub(super) const JUSTFILE_NAME: &str = "justfile";

pub(super) fn check_doc_parity_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if path == &config.general.agents_md_path {
    check_agents_md_budget(vfs, config, diagnostics);
  }
  let proofs_prefix = config.proofs.dir_prefix();
  if is_governed_markdown(path.as_str(), &proofs_prefix) {
    let mut slug_cache = BTreeMap::new();
    check_single_markdown_links(vfs, path, &mut slug_cache, diagnostics)?;
  }
  if is_doc_command_checked_markdown(path.as_str(), &proofs_prefix)
    && let Some(justfile_path) = vfs.find_file(JUSTFILE_NAME)
  {
    let live_commands = parse_justfile_public_commands(vfs.read_utf8(justfile_path)?);
    verify_markdown_just_commands(path, vfs.read_utf8(path)?, &live_commands, diagnostics);
  }
  paths::check_doc_path_parity_file(vfs, config, path, diagnostics)?;
  Ok(())
}

pub(super) fn check_agents_md_budget(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let hard = config.general.agents_md_hard_max_bytes;
  let soft = config.general.agents_md_soft_max_bytes;
  if hard == 0 && soft == 0 {
    return;
  }
  let path = &config.general.agents_md_path;
  let Some(bytes) = vfs.read_bytes(path) else {
    return;
  };
  if bytes.contains(&b'\r') {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "agents-md-budget",
      format!("{path} contains CRLF (`\\r`) line endings; convert strictly to LF."),
    ));
  }
  let len = bytes.len();
  if len >= hard || len >= soft {
    let limit = soft.min(hard);
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "agents-md-budget",
      format!("{path} is {len} bytes (>= {limit}-byte ceiling); compress and link `docs/style/`."),
    ));
  }
}

pub(super) fn check_markdown_links(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let proofs_prefix = config.proofs.dir_prefix();
  let mut slug_cache: BTreeMap<RepoPath, BTreeSet<String>> = BTreeMap::new();
  for path in vfs.files() {
    if is_governed_markdown(path.as_str(), &proofs_prefix) {
      check_single_markdown_links(vfs, path, &mut slug_cache, diagnostics)?;
    }
  }
  Ok(())
}

pub(super) fn check_doc_path_parity(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  paths::check_doc_path_parity(vfs, config, diagnostics)
}

pub(super) fn check_doc_command_parity(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let Some(justfile_path) = vfs.find_file(JUSTFILE_NAME) else {
    return Ok(());
  };
  let proofs_prefix = config.proofs.dir_prefix();
  let justfile_raw = vfs.read_utf8(justfile_path)?;
  let live_commands = parse_justfile_public_commands(justfile_raw);

  for path in vfs.files() {
    if !is_doc_command_checked_markdown(path.as_str(), &proofs_prefix) {
      continue;
    }
    let content = vfs.read_utf8(path)?;
    verify_markdown_just_commands(path, content, &live_commands, diagnostics);
  }
  Ok(())
}

fn check_single_markdown_links(
  vfs: &RepoVfs,
  path: &RepoPath,
  slug_cache: &mut BTreeMap<RepoPath, BTreeSet<String>>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let content = vfs.read_utf8(path)?;
  for (event, range) in MdParser::new_ext(content, Options::all()).into_offset_iter() {
    if let Event::Start(Tag::Link { dest_url: destination_url, .. }) = event {
      let line = line_number_at_offset(content, range.start);
      validate_markdown_link_destination(
        vfs,
        (path, line, &destination_url),
        slug_cache,
        diagnostics,
      )?;
    }
  }
  Ok(())
}

fn validate_markdown_link_destination(
  vfs: &RepoVfs,
  site: (&RepoPath, usize, &str),
  slug_cache: &mut BTreeMap<RepoPath, BTreeSet<String>>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let (path, line, destination) = site;
  if destination.is_empty()
    || destination.contains("://")
    || destination.starts_with("mailto:")
    || destination.contains('<')
    || destination.contains('{')
  {
    return Ok(());
  }
  let (raw_path, optional_anchor) = match destination.split_once('#') {
    Some((p, a)) => (p, Some(a)),
    None => (destination, None),
  };
  let target_relative = if raw_path.is_empty() {
    path.as_str().to_owned()
  } else {
    resolve_posix_join(path.parent_dir(), raw_path)
  };
  if !vfs.exists(&target_relative) {
    diagnostics.push(Diagnostic::error(
      path,
      line,
      "markdown-links",
      format!("Broken Markdown link '{destination}' -> '{target_relative}' does not exist."),
    ));
    return Ok(());
  }
  if let Some(anchor) = optional_anchor
    && !anchor.is_empty()
    && has_extension(&target_relative, "md")
    && let Some(target_path) = vfs.find_file(&target_relative)
  {
    let slugs = match slug_cache.entry(target_path.clone()) {
      std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
      std::collections::btree_map::Entry::Vacant(entry) => {
        let md = vfs.read_utf8(target_path)?;
        entry.insert(gfm_heading_slugs(md))
      }
    };
    if !slugs.contains(anchor) {
      diagnostics.push(Diagnostic::error(
        path,
        line,
        "markdown-links",
        format!("Broken Markdown heading anchor '#{anchor}' in '{target_path}'."),
      ));
    }
  }
  Ok(())
}

fn is_doc_command_checked_markdown(path: &str, proofs_prefix: &str) -> bool {
  matches!(path, "AGENTS.md" | "README.md")
    || ((path.starts_with(".agents/")
      || path.starts_with(proofs_prefix)
      || path.starts_with("docs/style/"))
      && has_extension(path, "md"))
}

fn parse_justfile_public_commands(raw: &str) -> BTreeSet<String> {
  let mut commands = BTreeSet::new();
  let mut pending_private = false;

  for line in raw.lines() {
    if line.starts_with([' ', '\t']) {
      pending_private = false;
      continue;
    }
    let trimmed = line.split('#').next().unwrap_or_default().trim();
    if trimmed.is_empty() {
      continue;
    }
    if let Some(attribute_inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
      if attribute_inner.split(',').any(|part| part.trim() == "private") {
        pending_private = true;
      }
      continue;
    }
    if let Some(after_alias) = trimmed.strip_prefix("alias ")
      && let Some((lhs, _)) = after_alias.split_once(":=")
    {
      let alias_name = lhs.trim();
      if !pending_private && is_just_identifier(alias_name) {
        commands.insert(alias_name.to_owned());
      }
      pending_private = false;
      continue;
    }
    if trimmed.contains(":=")
      || trimmed.starts_with("set ")
      || trimmed.starts_with("export ")
      || trimmed.starts_with("import ")
      || trimmed.starts_with("mod ")
    {
      pending_private = false;
      continue;
    }
    if let Some((head, _)) = trimmed.split_once(':') {
      let head_clean = head.trim_start_matches('@').trim();
      let recipe_name = head_clean.split_whitespace().next().unwrap_or_default();
      if !pending_private && is_just_identifier(recipe_name) {
        commands.insert(recipe_name.to_owned());
      }
      pending_private = false;
    }
  }
  commands
}

fn is_just_identifier(candidate: &str) -> bool {
  !candidate.is_empty()
    && candidate
      .chars()
      .next()
      .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
    && candidate
      .chars()
      .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
}

fn verify_markdown_just_commands(
  path: &RepoPath,
  content: &str,
  live_commands: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut in_code_block = false;
  let mut is_shell_fence = false;
  let mut fence_offset = 0usize;
  let mut fence_buffer = String::new();

  for (event, range) in MdParser::new_ext(content, Options::all()).into_offset_iter() {
    match event {
      Event::Start(Tag::CodeBlock(kind)) => {
        in_code_block = true;
        fence_offset = range.start;
        fence_buffer.clear();
        is_shell_fence = match kind {
          CodeBlockKind::Fenced(info) => is_shell_fence_info(&info),
          CodeBlockKind::Indented => false,
        };
      }
      Event::End(TagEnd::CodeBlock) => {
        if is_shell_fence {
          let base_line = line_number_at_offset(content, fence_offset);
          for (i, line) in fence_buffer.lines().enumerate() {
            let uncommented = line.split('#').next().unwrap_or_default();
            report_unknown_just_recipes(
              path,
              base_line + i + 1,
              uncommented,
              live_commands,
              diagnostics,
            );
          }
        }
        in_code_block = false;
        is_shell_fence = false;
      }
      Event::Text(text) if in_code_block && is_shell_fence => fence_buffer.push_str(&text),
      Event::Code(code_span) if !in_code_block => {
        let line = line_number_at_offset(content, range.start);
        report_unknown_just_recipes(path, line, &code_span, live_commands, diagnostics);
      }
      _ => {}
    }
  }
}

fn is_shell_fence_info(info: &str) -> bool {
  let lang = info.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
  matches!(
    lang.as_str(),
    "bash" | "bat" | "cmd" | "console" | "powershell" | "pwsh" | "sh" | "shell" | "zsh"
  )
}

fn report_unknown_just_recipes(
  path: &RepoPath,
  line: usize,
  snippet: &str,
  live_commands: &BTreeSet<String>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for recipe in extract_just_recipe_invocations(snippet) {
    if !live_commands.contains(&recipe) {
      diagnostics.push(Diagnostic::error(
        path,
        line,
        "doc-command-parity",
        format!(
          "Unknown `just {recipe}` reference; no matching public recipe or alias exists in `justfile`."
        ),
      ));
    }
  }
}

fn extract_just_recipe_invocations(snippet: &str) -> Vec<String> {
  let tokens: Vec<&str> = snippet.split_whitespace().collect();
  let mut out = Vec::new();
  let mut index = 0usize;
  let mut at_command_start = true;

  while index < tokens.len() {
    let raw = tokens[index];
    if matches!(raw, "$" | ">" | "{" | "(" | "then" | "else" | "do") {
      at_command_start = true;
      index += 1;
      continue;
    }
    let ends_clause = raw.ends_with([';', '|', '&', ')']) || matches!(raw, ";" | "|" | "||" | "&&");
    let cleaned = trim_command_token(raw);
    if at_command_start && cleaned == "just" && !ends_clause {
      if let Some(&raw_next) = tokens.get(index + 1) {
        let next_ends =
          raw_next.ends_with([';', '|', '&', ')']) || matches!(raw_next, ";" | "|" | "||" | "&&");
        let candidate = trim_command_token(raw_next);
        if should_validate_just_target(candidate) {
          out.push(candidate.to_owned());
        }
        at_command_start = next_ends;
        index += 2;
        continue;
      }
      break;
    }
    at_command_start = ends_clause;
    index += 1;
  }
  out
}

fn trim_command_token(raw: &str) -> &str {
  let left = raw.trim_start_matches(['(', '{']);
  let trimmed = left.trim_end_matches([',', ';', ')']);
  if left.contains('{') { trimmed } else { trimmed.trim_end_matches('}') }
}

fn should_validate_just_target(candidate: &str) -> bool {
  !candidate.is_empty()
    && !candidate.starts_with(['-', '>', '<', '=', '!', '$', '"', '\''])
    && !candidate.contains(['<', '>', '/', '\\'])
    && !matches!(candidate, "|" | "||" | "&&" | ";")
}

#[cfg(test)]
#[path = "doc_parity_test.rs"]
mod tests;
