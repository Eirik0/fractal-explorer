//! Four-way toolchain semver parity (`toolchain-parity`) and `.clippy.toml` <-> `deny.toml`
//! duplicate-crate synchronization (`duplicate-crate-sync`).

use std::collections::BTreeSet;

use crate::diagnostics::{Diagnostic, LintError, RepoPath};
use crate::vfs::RepoVfs;

pub(super) const CLIPPY_CONFIG_NAME: &str = ".clippy.toml";
pub(super) const CI_MANIFEST: &str = ".github/ci.toml";
pub(super) const RELEASE_WORKFLOW_MANIFEST: &str = ".github/workflows/release.yaml";
pub(super) const DENY_CONFIG_NAME: &str = "deny.toml";
pub(super) const MISE_MANIFEST: &str = "mise.toml";
pub(super) const RUST_TOOLCHAIN_MANIFEST: &str = "rust-toolchain.toml";

pub(super) fn check_toolchain_and_duplicate_crate_parity(
  vfs: &RepoVfs,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if let Some(toolchain_path) = vfs.find_file(RUST_TOOLCHAIN_MANIFEST) {
    verify_rust_toolchain_semver(vfs, toolchain_path, diags)?;
  }
  if let (Some(mise_path), Some(ci_path)) =
    (vfs.find_file(MISE_MANIFEST), vfs.find_file(CI_MANIFEST))
  {
    verify_four_way_semver(vfs, (mise_path, ci_path), None, diags)?;
  }
  if let (Some(clippy_path), Some(deny_path)) =
    (vfs.find_file(CLIPPY_CONFIG_NAME), vfs.find_file(DENY_CONFIG_NAME))
  {
    verify_duplicate_crate_sync(vfs, clippy_path, deny_path, None, diags)?;
  }
  Ok(())
}

pub(super) fn check_toolchain_parity_file(
  vfs: &RepoVfs,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  match rel.as_str() {
    RUST_TOOLCHAIN_MANIFEST => verify_rust_toolchain_semver(vfs, rel, diags)?,
    MISE_MANIFEST | CI_MANIFEST | RELEASE_WORKFLOW_MANIFEST => {
      if let (Some(mise_path), Some(ci_path)) =
        (vfs.find_file(MISE_MANIFEST), vfs.find_file(CI_MANIFEST))
      {
        verify_four_way_semver(vfs, (mise_path, ci_path), Some(rel), diags)?;
      }
    }
    CLIPPY_CONFIG_NAME | DENY_CONFIG_NAME => {
      if let (Some(clippy_path), Some(deny_path)) =
        (vfs.find_file(CLIPPY_CONFIG_NAME), vfs.find_file(DENY_CONFIG_NAME))
      {
        verify_duplicate_crate_sync(vfs, clippy_path, deny_path, Some(rel), diags)?;
      }
    }
    _ => {}
  }
  Ok(())
}

fn verify_rust_toolchain_semver(
  vfs: &RepoVfs,
  toolchain_path: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(vfs.read_utf8(toolchain_path)?)
    .map_err(|e| LintError::Parse { path: toolchain_path.clone(), message: e.to_string() })?;
  let channel = parsed
    .get("toolchain")
    .and_then(|t| t.get("channel"))
    .and_then(toml::Value::as_str)
    .unwrap_or_default();
  if !is_exact_semver(channel) {
    diags.push(Diagnostic::error(
      toolchain_path,
      1,
      "toolchain-parity",
      format!(
        "`rust-toolchain.toml` [toolchain].channel ('{channel}') must pin an exact `X.Y.Z` semver."
      ),
    ));
  }
  Ok(())
}

fn verify_four_way_semver(
  vfs: &RepoVfs,
  manifests: (&RepoPath, &RepoPath),
  focus_file: Option<&RepoPath>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let (mise_path, ci_path) = manifests;
  let Some(mise) = parse_toml_manifest(vfs, mise_path, focus_file)? else {
    return Ok(());
  };
  let Some(ci) = parse_toml_manifest(vfs, ci_path, focus_file)? else {
    return Ok(());
  };
  let release_doc = match vfs.find_file(RELEASE_WORKFLOW_MANIFEST) {
    Some(release_path) => match vfs.read_utf8(release_path) {
      Ok(raw) => Some((release_path, raw)),
      Err(LintError::Parse { .. }) if focus_file.is_some_and(|focused| focused != release_path) => {
        None
      }
      Err(err) => return Err(err),
    },
    None => None,
  };
  verify_mise_and_ci_semver((mise_path, &mise), (ci_path, &ci), release_doc, focus_file, diags);
  Ok(())
}

fn verify_mise_and_ci_semver(
  mise_doc: (&RepoPath, &toml::Value),
  ci_doc: (&RepoPath, &toml::Value),
  release_doc: Option<(&RepoPath, &str)>,
  focus_file: Option<&RepoPath>,
  diags: &mut Vec<Diagnostic>,
) {
  let (mise_path, mise) = mise_doc;
  let (ci_path, ci) = ci_doc;
  let Some(tools) = mise.get("tools").and_then(toml::Value::as_table) else {
    if focus_file.is_none_or(|f| f == mise_path) {
      diags.push(Diagnostic::error(
        mise_path,
        1,
        "toolchain-parity",
        "`mise.toml` is missing its `[tools]` version table.",
      ));
    }
    return;
  };
  if focus_file.is_none_or(|f| f == mise_path) {
    for (tool_key, val) in tools {
      let ver = val.as_str().unwrap_or_default();
      if !is_exact_semver(ver) {
        diags.push(Diagnostic::error(
          mise_path,
          1,
          "toolchain-parity",
          format!("`mise.toml` tool '{tool_key}' ('{ver}') must pin an exact `X.Y.Z` semver."),
        ));
      }
    }
  }

  verify_env_version_parity((mise_path, tools), (ci_path, ci), release_doc, focus_file, diags);
  verify_ci_tool_version_parity((mise_path, tools), (ci_path, ci), focus_file, diags);
}

fn verify_env_version_parity(
  mise_tools: (&RepoPath, &toml::map::Map<String, toml::Value>),
  ci_doc: (&RepoPath, &toml::Value),
  release_doc: Option<(&RepoPath, &str)>,
  focus_file: Option<&RepoPath>,
  diags: &mut Vec<Diagnostic>,
) {
  let (mise_path, tools) = mise_tools;
  let (ci_path, ci) = ci_doc;
  for (mise_key, env_key, check_release) in [
    ("core:node", "NODE_VERSION", true),
    ("core:python", "PYTHON_VERSION", true),
    ("aqua:astral-sh/uv", "UV_VERSION", false),
  ] {
    let mise_ver = tools.get(mise_key).and_then(toml::Value::as_str).unwrap_or_default();
    let ci_ver = lookup_ci_env(ci, env_key);
    let release_drifted = check_release
      && release_doc.is_some_and(|(_, raw)| !raw.contains(&format!("{env_key}: \"{mise_ver}\"")));
    let ci_drifted = mise_ver != ci_ver;
    if !is_exact_semver(mise_ver) || ci_drifted || release_drifted {
      let emit_path = match focus_file {
        None => Some(mise_path),
        Some(f) if f == mise_path => Some(mise_path),
        Some(f) if f == ci_path && ci_drifted => Some(ci_path),
        Some(f) if release_doc.is_some_and(|(rp, _)| f == rp) && release_drifted => Some(f),
        Some(_) => None,
      };
      if let Some(target) = emit_path {
        let mut diag = Diagnostic::error(
          target,
          1,
          "toolchain-parity",
          format!("{env_key} drift across `mise.toml`, `.github/ci.toml`, and `release.yaml`."),
        );
        if target != mise_path {
          diag = diag.with_waiver_target(mise_path);
        }
        diags.push(diag);
      }
    }
  }
}

fn verify_ci_tool_version_parity(
  mise_tools: (&RepoPath, &toml::map::Map<String, toml::Value>),
  ci_doc: (&RepoPath, &toml::Value),
  focus_file: Option<&RepoPath>,
  diags: &mut Vec<Diagnostic>,
) {
  let (mise_path, tools) = mise_tools;
  let (ci_path, ci) = ci_doc;
  for (mise_key, tc_id) in [
    ("aqua:EmbarkStudios/cargo-deny", "cargo-deny"),
    ("aqua:nextest-rs/nextest/cargo-nextest", "cargo-nextest"),
    ("aqua:casey/just", "just"),
  ] {
    let mise_ver = tools.get(mise_key).and_then(toml::Value::as_str).unwrap_or_default();
    let expected_spec = format!("{tc_id}@{mise_ver}");
    let actual_spec = lookup_ci_install_tool(ci, tc_id);
    if !is_exact_semver(mise_ver) || actual_spec != expected_spec {
      let emit_path = match focus_file {
        None => Some(ci_path),
        Some(f) if f == ci_path => Some(ci_path),
        Some(f) if f == mise_path => Some(mise_path),
        Some(_) => None,
      };
      if let Some(target) = emit_path {
        let mut diag = Diagnostic::error(
          target,
          1,
          "toolchain-parity",
          format!(
            "Toolchain '{tc_id}' drift between `mise.toml` ('{mise_ver}') and `.github/ci.toml` ('{actual_spec}')."
          ),
        );
        if target != ci_path {
          diag = diag.with_waiver_target(ci_path);
        }
        diags.push(diag);
      }
    }
  }
}

fn verify_duplicate_crate_sync(
  vfs: &RepoVfs,
  clippy_path: &RepoPath,
  deny_path: &RepoPath,
  focus_file: Option<&RepoPath>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(clippy) = parse_toml_manifest(vfs, clippy_path, focus_file)? else {
    return Ok(());
  };
  let Some(deny) = parse_toml_manifest(vfs, deny_path, focus_file)? else {
    return Ok(());
  };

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
    let emit_path = focus_file.unwrap_or(deny_path);
    let mut diag = Diagnostic::error(
      emit_path,
      1,
      "duplicate-crate-sync",
      format!(
        "`.clippy.toml` allowed-duplicate-crates ({clippy_duplicates:?}) drifted from `deny.toml` [bans].skip ({deny_duplicates:?})."
      ),
    );
    if emit_path != deny_path {
      diag = diag.with_waiver_target(deny_path);
    }
    diags.push(diag);
  }
  Ok(())
}

fn parse_toml_manifest(
  vfs: &RepoVfs,
  manifest_path: &RepoPath,
  focus_file: Option<&RepoPath>,
) -> Result<Option<toml::Value>, LintError> {
  let is_peer = focus_file.is_some_and(|focused| focused != manifest_path);
  let raw = match vfs.read_utf8(manifest_path) {
    Ok(raw) => raw,
    Err(LintError::Parse { .. }) if is_peer => return Ok(None),
    Err(err) => return Err(err),
  };
  match toml::from_str(raw) {
    Ok(parsed) => Ok(Some(parsed)),
    Err(_) if is_peer => Ok(None),
    Err(err) => Err(LintError::Parse { path: manifest_path.clone(), message: err.to_string() }),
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

#[cfg(test)]
#[path = "toolchain_parity_test.rs"]
mod tests;
