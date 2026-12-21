//! Toolchain semver parity, duplicate-crate sync, `AGENTS.md` budget, link, path, and `just`
//! parity gates.

mod paths;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser as MdParser, Tag, TagEnd};

use crate::config::{
  TarskiConfig,
  has_ext,
  is_governed_markdown,
  line_number_at_offset,
  resolve_posix_join,
};
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::rules::proofs::gfm_heading_slugs;
use crate::vfs::RepoVfs;

pub(super) fn check_doc_parity_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if rel == cfg.general.agents_md_path {
    check_agents_md_budget(vfs, cfg, diags);
  }
  if matches!(
    rel,
    "mise.toml"
      | ".github/ci.toml"
      | "rust-toolchain.toml"
      | ".github/workflows/release.yaml"
      | ".clippy.toml"
      | "deny.toml"
  ) {
    check_toolchain_and_duplicate_crate_parity(vfs, file_set, diags)?;
  }
  let proofs_prefix = cfg.proofs.dir_prefix();
  if is_governed_markdown(rel, &proofs_prefix) {
    let mut slug_cache = BTreeMap::new();
    check_single_markdown_links(vfs, rel, &mut slug_cache, diags)?;
  }
  if is_doc_command_checked_markdown(rel, &proofs_prefix) && file_set.contains("justfile") {
    let live_commands = parse_justfile_public_commands(vfs.read_utf8("justfile")?);
    verify_markdown_just_commands(rel, vfs.read_utf8(rel)?, &live_commands, diags);
  }
  paths::check_doc_path_parity_file(vfs, cfg, rel, diags)?;
  Ok(())
}

pub(super) fn check_toolchain_and_duplicate_crate_parity(
  vfs: &RepoVfs,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if file_set.contains("mise.toml") && file_set.contains(".github/ci.toml") {
    verify_four_way_semver(vfs, file_set, diags)?;
  }
  if file_set.contains(".clippy.toml") && file_set.contains("deny.toml") {
    verify_duplicate_crate_sync(vfs, diags)?;
  }
  Ok(())
}

pub(super) fn check_agents_md_budget(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) {
  let rel = &cfg.general.agents_md_path;
  let Some(bytes) = vfs.read_bytes(rel) else {
    return;
  };
  if bytes.contains(&b'\r') {
    diags.push(Diagnostic::error(
      rel.clone(),
      1,
      "agents-md-budget",
      format!("{rel} contains CRLF (`\\r`) line endings; convert strictly to LF."),
    ));
  }
  let len = bytes.len();
  let hard = cfg.general.agents_md_hard_max_bytes;
  let soft = cfg.general.agents_md_soft_max_bytes;
  if len >= hard || len >= soft {
    let limit = soft.min(hard);
    diags.push(Diagnostic::error(
      rel.clone(),
      1,
      "agents-md-budget",
      format!("{rel} is {len} bytes (>= {limit}-byte ceiling); compress and link `docs/style/`."),
    ));
  }
}

pub(super) fn check_markdown_links(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let proofs_prefix = cfg.proofs.dir_prefix();
  let mut slug_cache: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  for rel in vfs.files() {
    if is_governed_markdown(rel, &proofs_prefix) {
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
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !file_set.contains("justfile") {
    return Ok(());
  }
  let proofs_prefix = cfg.proofs.dir_prefix();
  let justfile_raw = vfs.read_utf8("justfile")?;
  let live_commands = parse_justfile_public_commands(justfile_raw);

  for rel in vfs.files() {
    if !is_doc_command_checked_markdown(rel, &proofs_prefix) {
      continue;
    }
    let content = vfs.read_utf8(rel)?;
    verify_markdown_just_commands(rel, content, &live_commands, diags);
  }
  Ok(())
}

fn verify_four_way_semver(
  vfs: &RepoVfs,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if file_set.contains("rust-toolchain.toml") {
    verify_rust_toolchain_semver(vfs, diags)?;
  }
  let mise: toml::Value = toml::from_str(vfs.read_utf8("mise.toml")?)
    .map_err(|e| LintError::Parse { path: "mise.toml".to_owned(), message: e.to_string() })?;
  let ci: toml::Value = toml::from_str(vfs.read_utf8(".github/ci.toml")?)
    .map_err(|e| LintError::Parse { path: ".github/ci.toml".to_owned(), message: e.to_string() })?;
  let release_raw = if file_set.contains(".github/workflows/release.yaml") {
    Some(vfs.read_utf8(".github/workflows/release.yaml")?)
  } else {
    None
  };
  verify_mise_and_ci_semver(&mise, &ci, release_raw, diags);
  Ok(())
}

fn verify_rust_toolchain_semver(
  vfs: &RepoVfs,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(vfs.read_utf8("rust-toolchain.toml")?).map_err(|e| {
    LintError::Parse { path: "rust-toolchain.toml".to_owned(), message: e.to_string() }
  })?;
  let channel = parsed
    .get("toolchain")
    .and_then(|t| t.get("channel"))
    .and_then(toml::Value::as_str)
    .unwrap_or_default();
  if !is_exact_semver(channel) {
    diags.push(Diagnostic::error(
      "rust-toolchain.toml",
      1,
      "toolchain-parity",
      format!(
        "`rust-toolchain.toml` [toolchain].channel ('{channel}') must pin an exact `X.Y.Z` semver."
      ),
    ));
  }
  Ok(())
}

fn verify_mise_and_ci_semver(
  mise: &toml::Value,
  ci: &toml::Value,
  release_raw: Option<&str>,
  diags: &mut Vec<Diagnostic>,
) {
  let Some(tools) = mise.get("tools").and_then(toml::Value::as_table) else {
    diags.push(Diagnostic::error(
      "mise.toml",
      1,
      "toolchain-parity",
      "`mise.toml` is missing its `[tools]` version table.",
    ));
    return;
  };
  for (tool_key, val) in tools {
    let ver = val.as_str().unwrap_or_default();
    if !is_exact_semver(ver) {
      diags.push(Diagnostic::error(
        "mise.toml",
        1,
        "toolchain-parity",
        format!("`mise.toml` tool '{tool_key}' ('{ver}') must pin an exact `X.Y.Z` semver."),
      ));
    }
  }

  for (mise_key, env_key, check_release) in [
    ("core:node", "NODE_VERSION", true),
    ("core:python", "PYTHON_VERSION", true),
    ("aqua:astral-sh/uv", "UV_VERSION", false),
  ] {
    let mise_ver = tools.get(mise_key).and_then(toml::Value::as_str).unwrap_or_default();
    let ci_ver = lookup_ci_env(ci, env_key);
    let release_ok = !check_release
      || release_raw.is_none_or(|raw| raw.contains(&format!("{env_key}: \"{mise_ver}\"")));
    if !is_exact_semver(mise_ver) || mise_ver != ci_ver || !release_ok {
      diags.push(Diagnostic::error(
        "mise.toml",
        1,
        "toolchain-parity",
        format!("{env_key} drift across `mise.toml`, `.github/ci.toml`, and `release.yaml`."),
      ));
    }
  }

  for (mise_key, tc_id) in [
    ("aqua:EmbarkStudios/cargo-deny", "cargo-deny"),
    ("aqua:nextest-rs/nextest/cargo-nextest", "cargo-nextest"),
    ("aqua:casey/just", "just"),
  ] {
    let mise_ver = tools.get(mise_key).and_then(toml::Value::as_str).unwrap_or_default();
    let expected_spec = format!("{tc_id}@{mise_ver}");
    let actual_spec = lookup_ci_install_tool(ci, tc_id);
    if !is_exact_semver(mise_ver) || actual_spec != expected_spec {
      diags.push(Diagnostic::error(
        ".github/ci.toml",
        1,
        "toolchain-parity",
        format!(
          "Toolchain '{tc_id}' drift between `mise.toml` ('{mise_ver}') and `.github/ci.toml` ('{actual_spec}')."
        ),
      ));
    }
  }
}

fn lookup_ci_env<'a>(ci: &'a toml::Value, key: &str) -> &'a str {
  ci.get("env").and_then(|e| e.get(key)).and_then(toml::Value::as_str).unwrap_or_default()
}

fn lookup_ci_install_tool<'a>(ci: &'a toml::Value, tc_id: &str) -> &'a str {
  ci.get("toolchains")
    .and_then(|t| t.get(tc_id))
    .and_then(|tc| tc.get("with"))
    .and_then(|w| w.get("tool"))
    .and_then(toml::Value::as_str)
    .unwrap_or_default()
}

fn is_exact_semver(raw: &str) -> bool {
  let parts: Vec<&str> = raw.split('.').collect();
  parts.len() == 3
    && parts.iter().all(|seg| !seg.is_empty() && seg.chars().all(|ch| ch.is_ascii_digit()))
}

fn verify_duplicate_crate_sync(
  vfs: &RepoVfs,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let clippy: toml::Value = toml::from_str(vfs.read_utf8(".clippy.toml")?)
    .map_err(|e| LintError::Parse { path: ".clippy.toml".to_owned(), message: e.to_string() })?;
  let deny: toml::Value = toml::from_str(vfs.read_utf8("deny.toml")?)
    .map_err(|e| LintError::Parse { path: "deny.toml".to_owned(), message: e.to_string() })?;

  let clippy_duplicates: BTreeSet<String> = clippy
    .get("allowed-duplicate-crates")
    .and_then(toml::Value::as_array)
    .map_or_else(BTreeSet::new, |arr| {
      arr.iter().filter_map(toml::Value::as_str).map(str::to_owned).collect()
    });
  let deny_duplicates: BTreeSet<String> = deny
    .get("bans")
    .and_then(|b| b.get("skip"))
    .and_then(toml::Value::as_array)
    .map_or_else(BTreeSet::new, |arr| {
      arr
        .iter()
        .filter_map(|entry| entry.get("crate").and_then(toml::Value::as_str))
        .map(|spec| spec.split('@').next().unwrap_or(spec).to_owned())
        .collect()
    });

  if clippy_duplicates != deny_duplicates {
    diags.push(Diagnostic::error(
      "deny.toml",
      1,
      "duplicate-crate-sync",
      format!(
        "`.clippy.toml` allowed-duplicate-crates ({clippy_duplicates:?}) drifted from `deny.toml` [bans].skip ({deny_duplicates:?})."
      ),
    ));
  }
  Ok(())
}

fn check_single_markdown_links(
  vfs: &RepoVfs,
  rel: &str,
  slug_cache: &mut BTreeMap<String, BTreeSet<String>>,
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
  site: (&str, usize, &str),
  slug_cache: &mut BTreeMap<String, BTreeSet<String>>,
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
    rel.to_owned()
  } else {
    let parent = Path::new(rel)
      .parent()
      .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
    resolve_posix_join(&parent, raw_path)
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
    && vfs.is_file(&target_rel)
  {
    let slugs = match slug_cache.entry(target_rel.clone()) {
      std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
      std::collections::btree_map::Entry::Vacant(entry) => {
        let md = vfs.read_utf8(&target_rel)?;
        entry.insert(gfm_heading_slugs(md))
      }
    };
    if !slugs.contains(anchor) {
      diags.push(Diagnostic::error(
        rel,
        line,
        "markdown-links",
        format!("Broken Markdown heading anchor '#{anchor}' in '{target_rel}'."),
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
  rel: &str,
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
  rel: &str,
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
