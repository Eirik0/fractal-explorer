//! `AGENTS.md` byte/LF budget, Markdown link, path, and `just` command parity gates.

mod paths;

use std::collections::{BTreeMap, BTreeSet};

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser as MdParser, Tag, TagEnd};

use crate::config::{
  TarskiConfig,
  has_ext,
  is_governed_markdown,
  line_number_at_offset,
  resolve_posix_join,
};
use crate::diagnostics::{Diagnostic, LintError, RepoPath};
use crate::rules::proofs::gfm_heading_slugs;
use crate::vfs::RepoVfs;

pub(super) const JUSTFILE_NAME: &str = "justfile";

pub(super) fn check_doc_parity_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if rel == &cfg.general.agents_md_path {
    check_agents_md_budget(vfs, cfg, diags);
  }
  let proofs_prefix = cfg.proofs.dir_prefix();
  if is_governed_markdown(rel.as_str(), &proofs_prefix) {
    let mut slug_cache = BTreeMap::new();
    check_single_markdown_links(vfs, rel, &mut slug_cache, diags)?;
  }
  if is_doc_command_checked_markdown(rel.as_str(), &proofs_prefix)
    && let Some(justfile_path) = vfs.find_file(JUSTFILE_NAME)
  {
    let live_commands = parse_justfile_public_commands(vfs.read_utf8(justfile_path)?);
    verify_markdown_just_commands(rel, vfs.read_utf8(rel)?, &live_commands, diags);
  }
  paths::check_doc_path_parity_file(vfs, cfg, rel, diags)?;
  Ok(())
}

pub(super) fn check_agents_md_budget(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) {
  let hard = cfg.general.agents_md_hard_max_bytes;
  let soft = cfg.general.agents_md_soft_max_bytes;
  if hard == 0 && soft == 0 {
    return;
  }
  let path = &cfg.general.agents_md_path;
  let Some(bytes) = vfs.read_bytes(path) else {
    return;
  };
  if bytes.contains(&b'\r') {
    diags.push(Diagnostic::error(
      path,
      1,
      "agents-md-budget",
      format!("{path} contains CRLF (`\\r`) line endings; convert strictly to LF."),
    ));
  }
  let len = bytes.len();
  if len >= hard || len >= soft {
    let limit = soft.min(hard);
    diags.push(Diagnostic::error(
      path,
      1,
      "agents-md-budget",
      format!("{path} is {len} bytes (>= {limit}-byte ceiling); compress and link `docs/style/`."),
    ));
  }
}

pub(super) fn check_markdown_links(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let proofs_prefix = cfg.proofs.dir_prefix();
  let mut slug_cache: BTreeMap<RepoPath, BTreeSet<String>> = BTreeMap::new();
  for rel in vfs.files() {
    if is_governed_markdown(rel.as_str(), &proofs_prefix) {
      check_single_markdown_links(vfs, rel, &mut slug_cache, diags)?;
    }
  }
  Ok(())
}

pub(super) fn check_doc_path_parity(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  paths::check_doc_path_parity(vfs, cfg, diags)
}

pub(super) fn check_doc_command_parity(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(justfile_path) = vfs.find_file(JUSTFILE_NAME) else {
    return Ok(());
  };
  let proofs_prefix = cfg.proofs.dir_prefix();
  let justfile_raw = vfs.read_utf8(justfile_path)?;
  let live_commands = parse_justfile_public_commands(justfile_raw);

  for rel in vfs.files() {
    if !is_doc_command_checked_markdown(rel.as_str(), &proofs_prefix) {
      continue;
    }
    let content = vfs.read_utf8(rel)?;
    verify_markdown_just_commands(rel, content, &live_commands, diags);
  }
  Ok(())
}

fn check_single_markdown_links(
  vfs: &RepoVfs,
  rel: &RepoPath,
  slug_cache: &mut BTreeMap<RepoPath, BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let content = vfs.read_utf8(rel)?;
  for (event, range) in MdParser::new_ext(content, Options::all()).into_offset_iter() {
    if let Event::Start(Tag::Link { dest_url, .. }) = event {
      let line = line_number_at_offset(content, range.start);
      validate_markdown_link_dest(vfs, (rel, line, &dest_url), slug_cache, diags)?;
    }
  }
  Ok(())
}

fn validate_markdown_link_dest(
  vfs: &RepoVfs,
  site: (&RepoPath, usize, &str),
  slug_cache: &mut BTreeMap<RepoPath, BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let (rel, line, dest) = site;
  if dest.is_empty()
    || dest.contains("://")
    || dest.starts_with("mailto:")
    || dest.contains('<')
    || dest.contains('{')
  {
    return Ok(());
  }
  let (raw_path, opt_anchor) = match dest.split_once('#') {
    Some((p, a)) => (p, Some(a)),
    None => (dest, None),
  };
  let target_rel = if raw_path.is_empty() {
    rel.as_str().to_owned()
  } else {
    resolve_posix_join(rel.parent_dir(), raw_path)
  };
  if !vfs.exists(&target_rel) {
    diags.push(Diagnostic::error(
      rel,
      line,
      "markdown-links",
      format!("Broken Markdown link '{dest}' -> '{target_rel}' does not exist."),
    ));
    return Ok(());
  }
  if let Some(anchor) = opt_anchor
    && !anchor.is_empty()
    && has_ext(&target_rel, "md")
    && let Some(target_path) = vfs.find_file(&target_rel)
  {
    let slugs = match slug_cache.entry(target_path.clone()) {
      std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
      std::collections::btree_map::Entry::Vacant(entry) => {
        let md = vfs.read_utf8(target_path)?;
        entry.insert(gfm_heading_slugs(md))
      }
    };
    if !slugs.contains(anchor) {
      diags.push(Diagnostic::error(
        rel,
        line,
        "markdown-links",
        format!("Broken Markdown heading anchor '#{anchor}' in '{target_path}'."),
      ));
    }
  }
  Ok(())
}

fn is_doc_command_checked_markdown(rel: &str, proofs_prefix: &str) -> bool {
  matches!(rel, "AGENTS.md" | "README.md")
    || ((rel.starts_with(".agents/")
      || rel.starts_with(proofs_prefix)
      || rel.starts_with("docs/style/"))
      && has_ext(rel, "md"))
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
    if let Some(attr_inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
      if attr_inner.split(',').any(|part| part.trim() == "private") {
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
    && candidate.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
    && candidate.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
}

fn verify_markdown_just_commands(
  rel: &RepoPath,
  content: &str,
  live_commands: &BTreeSet<String>,
  diags: &mut Vec<Diagnostic>,
) {
  let mut in_code_block = false;
  let mut is_shell_fence = false;
  let mut fence_offset = 0usize;
  let mut fence_buf = String::new();

  for (event, range) in MdParser::new_ext(content, Options::all()).into_offset_iter() {
    match event {
      Event::Start(Tag::CodeBlock(kind)) => {
        in_code_block = true;
        fence_offset = range.start;
        fence_buf.clear();
        is_shell_fence = match kind {
          CodeBlockKind::Fenced(info) => is_shell_fence_info(&info),
          CodeBlockKind::Indented => false,
        };
      }
      Event::End(TagEnd::CodeBlock) => {
        if is_shell_fence {
          let base_line = line_number_at_offset(content, fence_offset);
          for (idx, line) in fence_buf.lines().enumerate() {
            let uncommented = line.split('#').next().unwrap_or_default();
            report_unknown_just_recipes(
              rel,
              base_line + idx + 1,
              uncommented,
              live_commands,
              diags,
            );
          }
        }
        in_code_block = false;
        is_shell_fence = false;
      }
      Event::Text(text) if in_code_block && is_shell_fence => fence_buf.push_str(&text),
      Event::Code(code_span) if !in_code_block => {
        let line = line_number_at_offset(content, range.start);
        report_unknown_just_recipes(rel, line, &code_span, live_commands, diags);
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
  rel: &RepoPath,
  line: usize,
  snippet: &str,
  live_commands: &BTreeSet<String>,
  diags: &mut Vec<Diagnostic>,
) {
  for recipe in extract_just_recipe_invocations(snippet) {
    if !live_commands.contains(&recipe) {
      diags.push(Diagnostic::error(
        rel,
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
  let mut idx = 0usize;
  let mut at_cmd_start = true;

  while idx < tokens.len() {
    let raw = tokens[idx];
    if matches!(raw, "$" | ">" | "{" | "(" | "then" | "else" | "do") {
      at_cmd_start = true;
      idx += 1;
      continue;
    }
    let ends_clause = raw.ends_with([';', '|', '&', ')']) || matches!(raw, ";" | "|" | "||" | "&&");
    let cleaned = trim_command_token(raw);
    if at_cmd_start && cleaned == "just" && !ends_clause {
      if let Some(&raw_next) = tokens.get(idx + 1) {
        let next_ends =
          raw_next.ends_with([';', '|', '&', ')']) || matches!(raw_next, ";" | "|" | "||" | "&&");
        let candidate = trim_command_token(raw_next);
        if should_validate_just_target(candidate) {
          out.push(candidate.to_owned());
        }
        at_cmd_start = next_ends;
        idx += 2;
        continue;
      }
      break;
    }
    at_cmd_start = ends_clause;
    idx += 1;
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
