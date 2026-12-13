//! Four-way exact semver parity, duplicate-crate sync, `AGENTS.md` budget, and Markdown link gates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use pulldown_cmark::{Event, Options, Parser as MdParser, Tag};

use crate::config::{
  Diagnostic,
  LintError,
  RepoLintConfig,
  has_ext,
  line_number_at_offset,
  normalize_rel_path,
  resolve_posix_join,
};
use crate::outline::gfm_heading_slugs;
use crate::repo_io::read_utf8;

pub(super) fn check_toolchain_and_duplicate_crate_parity(
  repo_root: &Path,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if file_set.contains("mise.toml") && file_set.contains(".github/ci.toml") {
    verify_four_way_semver(repo_root, file_set, diags)?;
  }
  if file_set.contains(".clippy.toml") && file_set.contains("deny.toml") {
    verify_duplicate_crate_sync(repo_root, diags)?;
  }
  Ok(())
}

pub(super) fn check_agents_md_budget(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let rel = &cfg.general.agents_md_path;
  let full = repo_root.join(rel);
  if !full.is_file() {
    return Ok(());
  }
  let bytes = fs::read(&full).map_err(|source| LintError::Io { path: full, source })?;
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
  Ok(())
}

pub(super) fn check_markdown_links(
  repo_root: &Path,
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let mut slug_cache: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  for rel in files {
    if !is_governed_markdown(rel) {
      continue;
    }
    let content = read_utf8(&repo_root.join(rel))?;
    for (event, range) in MdParser::new_ext(&content, Options::all()).into_offset_iter() {
      if let Event::Start(Tag::Link { dest_url, .. }) = event {
        let line = line_number_at_offset(&content, range.start);
        validate_markdown_link_dest(repo_root, (rel, line, &dest_url), &mut slug_cache, diags)?;
      }
    }
  }
  Ok(())
}

fn verify_four_way_semver(
  repo_root: &Path,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if file_set.contains("rust-toolchain.toml") {
    verify_rust_toolchain_semver(repo_root, diags)?;
  }
  let mise: toml::Value = toml::from_str(&read_utf8(&repo_root.join("mise.toml"))?)
    .map_err(|e| LintError::Parse { path: "mise.toml".to_owned(), message: e.to_string() })?;
  let ci: toml::Value = toml::from_str(&read_utf8(&repo_root.join(".github/ci.toml"))?)
    .map_err(|e| LintError::Parse { path: ".github/ci.toml".to_owned(), message: e.to_string() })?;
  let release_raw = if file_set.contains(".github/workflows/release.yaml") {
    Some(read_utf8(&repo_root.join(".github/workflows/release.yaml"))?)
  } else {
    None
  };
  verify_mise_and_ci_semver(&mise, &ci, release_raw.as_deref(), diags);
  Ok(())
}

fn verify_rust_toolchain_semver(
  repo_root: &Path,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value =
    toml::from_str(&read_utf8(&repo_root.join("rust-toolchain.toml"))?).map_err(|e| {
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
  repo_root: &Path,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let clippy: toml::Value = toml::from_str(&read_utf8(&repo_root.join(".clippy.toml"))?)
    .map_err(|e| LintError::Parse { path: ".clippy.toml".to_owned(), message: e.to_string() })?;
  let deny: toml::Value = toml::from_str(&read_utf8(&repo_root.join("deny.toml"))?)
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

fn is_governed_markdown(rel: &str) -> bool {
  matches!(rel, "AGENTS.md" | "README.md")
    || ((rel.starts_with("docs/") || rel.starts_with(".agents/")) && has_ext(rel, "md"))
}

fn validate_markdown_link_dest(
  repo_root: &Path,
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
  let target_full = repo_root.join(&target_rel);
  if !target_full.exists() {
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
    && target_full.is_file()
  {
    let slugs = match slug_cache.entry(target_rel.clone()) {
      std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
      std::collections::btree_map::Entry::Vacant(entry) => {
        let md = read_utf8(&target_full)?;
        entry.insert(gfm_heading_slugs(&md))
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
