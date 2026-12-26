//! Four-way toolchain semver parity (`toolchain-parity`) and `.clippy.toml` <-> `deny.toml`
//! duplicate-crate synchronization (`duplicate-crate-sync`).

use std::collections::BTreeSet;

use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::vfs::RepoVfs;

pub(super) const CLIPPY_CONFIG_NAME: &str = ".clippy.toml";
pub(super) const CI_MANIFEST: &str = ".github/ci.toml";
pub(super) const RELEASE_WORKFLOW_MANIFEST: &str = ".github/workflows/release.yaml";
pub(super) const DENY_CONFIG_NAME: &str = "deny.toml";
pub(super) const MISE_MANIFEST: &str = "mise.toml";
pub(super) const RUST_TOOLCHAIN_MANIFEST: &str = "rust-toolchain.toml";
const RUST_STABLE_TOOLCHAIN_ENV: &str = "RUST_STABLE_TOOLCHAIN";

type ReleaseDocument<'a> = (&'a RepoPath, &'a str);

pub(super) fn check_toolchain_and_duplicate_crate_parity(
  vfs: &RepoVfs,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if let Some(toolchain_path) = vfs.find_file(RUST_TOOLCHAIN_MANIFEST) {
    verify_rust_toolchain_parity(vfs, toolchain_path, None, diagnostics)?;
  }
  if let (Some(mise_path), Some(ci_path)) =
    (vfs.find_file(MISE_MANIFEST), vfs.find_file(CI_MANIFEST))
  {
    verify_four_way_semver(vfs, (mise_path, ci_path), None, diagnostics)?;
  }
  if let (Some(clippy_path), Some(deny_path)) =
    (vfs.find_file(CLIPPY_CONFIG_NAME), vfs.find_file(DENY_CONFIG_NAME))
  {
    verify_duplicate_crate_sync(vfs, clippy_path, deny_path, None, diagnostics)?;
  }
  Ok(())
}

pub(super) fn check_toolchain_parity_file(
  vfs: &RepoVfs,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  match path.as_str() {
    RUST_TOOLCHAIN_MANIFEST => verify_rust_toolchain_parity(vfs, path, Some(path), diagnostics)?,
    MISE_MANIFEST | CI_MANIFEST => {
      if let (Some(mise_path), Some(ci_path)) =
        (vfs.find_file(MISE_MANIFEST), vfs.find_file(CI_MANIFEST))
      {
        verify_four_way_semver(vfs, (mise_path, ci_path), Some(path), diagnostics)?;
      }
    }
    RELEASE_WORKFLOW_MANIFEST => {
      if let Some(toolchain_path) = vfs.find_file(RUST_TOOLCHAIN_MANIFEST) {
        verify_rust_toolchain_parity(vfs, toolchain_path, Some(path), diagnostics)?;
      }
      if let (Some(mise_path), Some(ci_path)) =
        (vfs.find_file(MISE_MANIFEST), vfs.find_file(CI_MANIFEST))
      {
        verify_four_way_semver(vfs, (mise_path, ci_path), Some(path), diagnostics)?;
      }
    }
    CLIPPY_CONFIG_NAME | DENY_CONFIG_NAME => {
      if let (Some(clippy_path), Some(deny_path)) =
        (vfs.find_file(CLIPPY_CONFIG_NAME), vfs.find_file(DENY_CONFIG_NAME))
      {
        verify_duplicate_crate_sync(vfs, clippy_path, deny_path, Some(path), diagnostics)?;
      }
    }
    _ => {}
  }
  Ok(())
}

fn verify_rust_toolchain_parity(
  vfs: &RepoVfs,
  toolchain_path: &RepoPath,
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let Some(parsed) = parse_toml_manifest(vfs, toolchain_path, focus_file)? else {
    return Ok(());
  };
  let channel = parsed
    .get("toolchain")
    .and_then(|t| t.get("channel"))
    .and_then(toml::Value::as_str)
    .unwrap_or_default();
  if !is_exact_semver(channel) && focus_file.is_none_or(|focused| focused == toolchain_path) {
    diagnostics.push(Diagnostic::error(
      toolchain_path,
      1,
      "toolchain-parity",
      format!(
        "`rust-toolchain.toml` [toolchain].channel ('{channel}') must pin an exact `X.Y.Z` semver."
      ),
    ));
  }
  let Some((_release_path, release_raw)) = read_release_document(vfs, focus_file)? else {
    return Ok(());
  };
  let release_channel = lookup_release_env(release_raw, RUST_STABLE_TOOLCHAIN_ENV);
  if release_channel != Some(channel) {
    let target = focus_file.unwrap_or(toolchain_path);
    let actual = release_channel.unwrap_or("<missing>");
    let mut diagnostic = Diagnostic::error(
      target,
      1,
      "toolchain-parity",
      format!(
        "{RUST_STABLE_TOOLCHAIN_ENV} drift between `rust-toolchain.toml` ('{channel}') and `{RELEASE_WORKFLOW_MANIFEST}` ('{actual}')."
      ),
    );
    if target != toolchain_path {
      diagnostic = diagnostic.with_waiver_target(toolchain_path);
    }
    diagnostics.push(diagnostic);
  }
  Ok(())
}

fn verify_four_way_semver(
  vfs: &RepoVfs,
  manifests: (&RepoPath, &RepoPath),
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let (mise_path, ci_path) = manifests;
  let Some(mise) = parse_toml_manifest(vfs, mise_path, focus_file)? else {
    return Ok(());
  };
  let Some(ci) = parse_toml_manifest(vfs, ci_path, focus_file)? else {
    return Ok(());
  };
  let release_document = read_release_document(vfs, focus_file)?;
  verify_mise_and_ci_semver(
    (mise_path, &mise),
    (ci_path, &ci),
    release_document,
    focus_file,
    diagnostics,
  );
  Ok(())
}

fn verify_mise_and_ci_semver(
  mise_document: (&RepoPath, &toml::Value),
  ci_document: (&RepoPath, &toml::Value),
  release_document: Option<ReleaseDocument<'_>>,
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (mise_path, mise) = mise_document;
  let (ci_path, ci) = ci_document;
  let Some(tools) = mise.get("tools").and_then(toml::Value::as_table) else {
    if focus_file.is_none_or(|f| f == mise_path) {
      diagnostics.push(Diagnostic::error(
        mise_path,
        1,
        "toolchain-parity",
        "`mise.toml` is missing its `[tools]` version table.",
      ));
    }
    return;
  };
  if focus_file.is_none_or(|f| f == mise_path) {
    for (tool_key, value) in tools {
      let version = value.as_str().unwrap_or_default();
      if !is_exact_semver(version) {
        diagnostics.push(Diagnostic::error(
          mise_path,
          1,
          "toolchain-parity",
          format!("`mise.toml` tool '{tool_key}' ('{version}') must pin an exact `X.Y.Z` semver."),
        ));
      }
    }
  }

  verify_env_version_parity(
    (mise_path, tools),
    (ci_path, ci),
    release_document,
    focus_file,
    diagnostics,
  );
  verify_ci_tool_version_parity((mise_path, tools), (ci_path, ci), focus_file, diagnostics);
}

fn verify_env_version_parity(
  mise_tools: (&RepoPath, &toml::map::Map<String, toml::Value>),
  ci_document: (&RepoPath, &toml::Value),
  release_document: Option<ReleaseDocument<'_>>,
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (mise_path, tools) = mise_tools;
  let (ci_path, ci) = ci_document;
  for (mise_key, env_key, check_release) in [
    ("core:node", "NODE_VERSION", true),
    ("core:python", "PYTHON_VERSION", true),
    ("aqua:astral-sh/uv", "UV_VERSION", false),
  ] {
    let mise_version = tools.get(mise_key).and_then(toml::Value::as_str).unwrap_or_default();
    let ci_version = lookup_ci_env(ci, env_key);
    let release_drifted = check_release
      && release_document
        .is_some_and(|(_, raw)| lookup_release_env(raw, env_key) != Some(mise_version));
    let ci_drifted = mise_version != ci_version;
    if !is_exact_semver(mise_version) || ci_drifted || release_drifted {
      let emit_path = match focus_file {
        None => Some(mise_path),
        Some(f) if f == mise_path => Some(mise_path),
        Some(f) if f == ci_path && ci_drifted => Some(ci_path),
        Some(f) if release_document.is_some_and(|(rp, _)| f == rp) && release_drifted => Some(f),
        Some(_) => None,
      };
      if let Some(target) = emit_path {
        let mut diagnostic = Diagnostic::error(
          target,
          1,
          "toolchain-parity",
          format!("{env_key} drift across `mise.toml`, `.github/ci.toml`, and `release.yaml`."),
        );
        if target != mise_path {
          diagnostic = diagnostic.with_waiver_target(mise_path);
        }
        diagnostics.push(diagnostic);
      }
    }
  }
}

fn verify_ci_tool_version_parity(
  mise_tools: (&RepoPath, &toml::map::Map<String, toml::Value>),
  ci_document: (&RepoPath, &toml::Value),
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (mise_path, tools) = mise_tools;
  let (ci_path, ci) = ci_document;
  for (mise_key, toolchain_id) in [
    ("aqua:EmbarkStudios/cargo-deny", "cargo-deny"),
    ("aqua:nextest-rs/nextest/cargo-nextest", "cargo-nextest"),
    ("aqua:casey/just", "just"),
  ] {
    let mise_version = tools.get(mise_key).and_then(toml::Value::as_str).unwrap_or_default();
    let expected_spec = format!("{toolchain_id}@{mise_version}");
    let actual_spec = lookup_ci_install_tool(ci, toolchain_id);
    if !is_exact_semver(mise_version) || actual_spec != expected_spec {
      let emit_path = match focus_file {
        None => Some(ci_path),
        Some(f) if f == ci_path => Some(ci_path),
        Some(f) if f == mise_path => Some(mise_path),
        Some(_) => None,
      };
      if let Some(target) = emit_path {
        let mut diagnostic = Diagnostic::error(
          target,
          1,
          "toolchain-parity",
          format!(
            "Toolchain '{toolchain_id}' drift between `mise.toml` ('{mise_version}') and `.github/ci.toml` ('{actual_spec}')."
          ),
        );
        if target != ci_path {
          diagnostic = diagnostic.with_waiver_target(ci_path);
        }
        diagnostics.push(diagnostic);
      }
    }
  }
}

fn verify_duplicate_crate_sync(
  vfs: &RepoVfs,
  clippy_path: &RepoPath,
  deny_path: &RepoPath,
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let Some(clippy) = parse_toml_manifest(vfs, clippy_path, focus_file)? else {
    return Ok(());
  };
  let Some(deny) = parse_toml_manifest(vfs, deny_path, focus_file)? else {
    return Ok(());
  };

  let clippy_duplicates: BTreeSet<String> = clippy
    .get("allowed-duplicate-crates")
    .and_then(toml::Value::as_array)
    .map_or_else(BTreeSet::new, |array| {
      array.iter().filter_map(toml::Value::as_str).map(str::to_owned).collect()
    });
  let deny_duplicates: BTreeSet<String> = deny
    .get("bans")
    .and_then(|b| b.get("skip"))
    .and_then(toml::Value::as_array)
    .map_or_else(BTreeSet::new, |array| {
      array
        .iter()
        .filter_map(|entry| entry.get("crate").and_then(toml::Value::as_str))
        .map(|spec| spec.split('@').next().unwrap_or(spec).to_owned())
        .collect()
    });

  if clippy_duplicates != deny_duplicates {
    let emit_path = focus_file.unwrap_or(deny_path);
    let mut diagnostic = Diagnostic::error(
      emit_path,
      1,
      "duplicate-crate-sync",
      format!(
        "`.clippy.toml` allowed-duplicate-crates ({clippy_duplicates:?}) drifted from `deny.toml` [bans].skip ({deny_duplicates:?})."
      ),
    );
    if emit_path != deny_path {
      diagnostic = diagnostic.with_waiver_target(deny_path);
    }
    diagnostics.push(diagnostic);
  }
  Ok(())
}

fn read_release_document<'a>(
  vfs: &'a RepoVfs,
  focus_file: Option<&RepoPath>,
) -> Result<Option<ReleaseDocument<'a>>, TarskiError> {
  let Some(release_path) = vfs.find_file(RELEASE_WORKFLOW_MANIFEST) else {
    return Ok(None);
  };
  match vfs.read_utf8(release_path) {
    Ok(raw) => Ok(Some((release_path, raw))),
    Err(TarskiError::Parse { .. }) if focus_file.is_some_and(|focused| focused != release_path) => {
      Ok(None)
    }
    Err(error) => Err(error),
  }
}

fn parse_toml_manifest(
  vfs: &RepoVfs,
  manifest_path: &RepoPath,
  focus_file: Option<&RepoPath>,
) -> Result<Option<toml::Value>, TarskiError> {
  let is_peer = focus_file.is_some_and(|focused| focused != manifest_path);
  let raw = match vfs.read_utf8(manifest_path) {
    Ok(raw) => raw,
    Err(TarskiError::Parse { .. }) if is_peer => return Ok(None),
    Err(error) => return Err(error),
  };
  match toml::from_str(raw) {
    Ok(parsed) => Ok(Some(parsed)),
    Err(_) if is_peer => Ok(None),
    Err(error) => {
      Err(TarskiError::Parse { path: manifest_path.clone(), message: error.to_string() })
    }
  }
}

fn lookup_release_env<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
  let mut in_env = false;
  for raw_line in raw.lines() {
    let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
    if !in_env {
      if line.trim_end() == "env:" {
        in_env = true;
      }
      continue;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
      continue;
    }
    if !line.starts_with("  ") {
      break;
    }
    let Some((entry_key, raw_value)) = trimmed.split_once(':') else {
      continue;
    };
    if entry_key.trim() == key {
      let without_comment = raw_value.split('#').next().unwrap_or(raw_value).trim();
      let unquoted = without_comment
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .or_else(|| without_comment.strip_prefix('\'').and_then(|rest| rest.strip_suffix('\'')))
        .unwrap_or(without_comment);
      return Some(unquoted);
    }
  }
  None
}

fn lookup_ci_env<'a>(ci: &'a toml::Value, key: &str) -> &'a str {
  ci.get("env").and_then(|e| e.get(key)).and_then(toml::Value::as_str).unwrap_or_default()
}

fn lookup_ci_install_tool<'a>(ci: &'a toml::Value, toolchain_id: &str) -> &'a str {
  ci.get("toolchains")
    .and_then(|t| t.get(toolchain_id))
    .and_then(|toolchain| toolchain.get("with"))
    .and_then(|w| w.get("tool"))
    .and_then(toml::Value::as_str)
    .unwrap_or_default()
}

fn is_exact_semver(raw: &str) -> bool {
  let parts: Vec<&str> = raw.split('.').collect();
  parts.len() == 3
    && parts.iter().all(|segment| {
      !segment.is_empty() && segment.chars().all(|character| character.is_ascii_digit())
    })
}

#[cfg(test)]
#[path = "toolchain_parity_test.rs"]
mod tests;
