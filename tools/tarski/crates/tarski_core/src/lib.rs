//! Pure Stratum `S0` static verification kernel operating strictly over in-memory/disk `RepoVfs`
//! snapshots (zero Git subprocesses and zero binary-symbol parsers).

#![forbid(unsafe_code)]

pub mod config;
pub mod diagnostics;
pub mod lang;
pub mod rules;
pub mod topology;
pub mod vfs;

mod rust_graph;
mod tarjan;
mod toml_scan;

use std::collections::{BTreeMap, BTreeSet};

use self::config::{
  DEFAULT_CONFIG_NAME,
  TarskiConfig,
  filter_and_check_baseline,
  filter_file_baseline,
  load_baseline_from_vfs,
  load_config_from_vfs,
};
use self::diagnostics::{
  Diagnostic,
  LintError,
  MAX_FIX_PASSES,
  apply_text_edits,
  normalize_rel_path,
  select_non_overlapping_edits,
};
pub use self::rules::{CheckDomain, ProofRefLink};
use self::vfs::RepoVfs;

/// Result of bounded fixed-point `TextEdit` convergence across a `RepoVfs` snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FixReport {
  pub updated_files: BTreeMap<String, String>,
  pub remaining_diagnostics: Vec<Diagnostic>,
  pub passes: usize,
}

/// Converge deterministic `Diagnostic::edits` across `domains` in `vfs` up to `MAX_FIX_PASSES`
/// passes without touching disk.
///
/// # Errors
///
/// Returns `LintError` if any inspected repository file or modified policy manifest fails decoding
/// or edit validation.
pub fn fix_vfs_domains(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  domains: &BTreeSet<CheckDomain>,
  baseline: &BTreeMap<String, BTreeSet<String>>,
) -> Result<FixReport, LintError> {
  let mut working_vfs = vfs.clone();
  let mut active_cfg = cfg.clone();
  let mut updated_files = BTreeMap::new();
  let mut passes = 0usize;

  while passes < MAX_FIX_PASSES {
    let raw_diags = check_vfs_domains(&working_vfs, &active_cfg, domains)?;
    let active_diags = filter_file_baseline(raw_diags, baseline);

    let mut by_file: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for diag in &active_diags {
      if !diag.edits.is_empty() {
        by_file.entry(diag.file.clone()).or_default().push(diag.clone());
      }
    }

    let mut changed_in_pass = false;
    let mut manifest_changed = false;
    for (file, file_diags) in &by_file {
      let current_src = working_vfs.read_utf8(file)?;
      let batch = select_non_overlapping_edits(current_src, file, file_diags);
      if batch.is_empty() {
        continue;
      }
      let next_src = apply_text_edits(current_src, &batch)?;
      if next_src != current_src {
        if file == DEFAULT_CONFIG_NAME || *file == active_cfg.general.project_manifest_path {
          manifest_changed = true;
        }
        working_vfs = working_vfs.with_overlay(file, next_src.as_bytes().to_vec());
        updated_files.insert(file.clone(), next_src);
        changed_in_pass = true;
      }
    }

    if !changed_in_pass {
      return Ok(FixReport { updated_files, remaining_diagnostics: active_diags, passes });
    }
    passes += 1;
    if manifest_changed && let Ok(reloaded) = load_config_from_vfs(&working_vfs) {
      active_cfg = reloaded;
    }
  }

  let final_raw = check_vfs_domains(&working_vfs, &active_cfg, domains)?;
  let remaining_diagnostics = filter_file_baseline(final_raw, baseline);
  Ok(FixReport { updated_files, remaining_diagnostics, passes })
}

/// Converge deterministic `Diagnostic::edits` for a single file `rel_path` inside `vfs` up to
/// `MAX_FIX_PASSES` passes in `O(single_file)`.
///
/// # Errors
///
/// Returns `LintError` if `rel_path` fails UTF-8 decoding, manifest parsing, or edit application.
pub fn fix_file_in_vfs(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel_path: &str,
  baseline: &BTreeMap<String, BTreeSet<String>>,
) -> Result<(String, Vec<Diagnostic>), LintError> {
  let norm = normalize_rel_path(rel_path);
  if !vfs.is_file(&norm) {
    return Ok((String::new(), Vec::new()));
  }
  let mut working_vfs = vfs.clone();
  let mut active_cfg = cfg.clone();
  let is_manifest = norm == DEFAULT_CONFIG_NAME || norm == active_cfg.general.project_manifest_path;
  if is_manifest && let Ok(reloaded) = load_config_from_vfs(&working_vfs) {
    active_cfg = reloaded;
  }

  let mut current_src = working_vfs.read_utf8(&norm)?.to_owned();
  let mut passes = 0usize;
  while passes < MAX_FIX_PASSES {
    let active_diags =
      filter_file_baseline(check_file(&working_vfs, &active_cfg, &norm)?, baseline);
    let batch = select_non_overlapping_edits(&current_src, &norm, &active_diags);
    if batch.is_empty() {
      return Ok((current_src, active_diags));
    }
    let next_src = apply_text_edits(&current_src, &batch)?;
    if next_src == current_src {
      return Ok((current_src, active_diags));
    }
    current_src = next_src;
    working_vfs = working_vfs.with_overlay(&norm, current_src.as_bytes().to_vec());
    if is_manifest && let Ok(reloaded) = load_config_from_vfs(&working_vfs) {
      active_cfg = reloaded;
    }
    passes += 1;
  }

  let remaining = filter_file_baseline(check_file(&working_vfs, &active_cfg, &norm)?, baseline);
  Ok((current_src, remaining))
}

/// Load policy and optional waiver manifests from `vfs` and execute all pure `S0` analyzers.
///
/// # Errors
///
/// Returns `LintError` if policy/waiver manifests or repository files fail decoding.
pub fn check_vfs(vfs: &RepoVfs) -> Result<Vec<Diagnostic>, LintError> {
  let cfg = load_config_from_vfs(vfs)?;
  let baseline = load_baseline_from_vfs(vfs, &cfg.general.baseline_path)?;
  let raw_diags = check_vfs_raw(vfs, &cfg)?;
  Ok(filter_and_check_baseline(raw_diags, &baseline, &cfg.general.baseline_path))
}

/// Execute all pure `S0` analyzers against `vfs` using an already-parsed `TarskiConfig`.
///
/// # Errors
///
/// Returns `LintError` if any repository file cannot be read or parsed.
pub fn check_vfs_raw(vfs: &RepoVfs, cfg: &TarskiConfig) -> Result<Vec<Diagnostic>, LintError> {
  check_vfs_domains(vfs, cfg, &CheckDomain::all_set())
}

/// Execute only the selected `domains` of pure `S0` analyzers against `vfs`.
///
/// # Errors
///
/// Returns `LintError` if any inspected repository file cannot be read or parsed.
pub fn check_vfs_domains(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  domains: &BTreeSet<CheckDomain>,
) -> Result<Vec<Diagnostic>, LintError> {
  let mut raw_diags = Vec::new();
  if domains.contains(&CheckDomain::Topology) {
    raw_diags.extend(topology::check_topology(vfs, cfg)?);
  }
  if domains.contains(&CheckDomain::Rust) {
    rust_graph::check_rust_crate_visibility_and_deps(vfs, &mut raw_diags)?;
  }
  raw_diags.extend(lang::check_languages_for_domains(vfs, cfg, domains)?);
  Ok(raw_diags)
}

/// Execute file-scoped `S0` checks (`topology` and `lang`) for a single normalized `rel_path`
/// inside `vfs` without re-scanning unrelated repository files.
///
/// # Errors
///
/// Returns `LintError` if `rel_path` or its enclosing crate/proof manifests fail decoding.
pub fn check_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel_path: &str,
) -> Result<Vec<Diagnostic>, LintError> {
  let norm = normalize_rel_path(rel_path);
  if !vfs.is_file(&norm) {
    return Ok(Vec::new());
  }
  let mut diags = topology::check_topology_file(vfs, cfg, &norm)?;
  rust_graph::check_rust_crate_visibility_and_deps_file(vfs, &norm, &mut diags)?;
  diags.extend(lang::check_language_file(vfs, cfg, &norm)?);
  diags.retain(|diag| diag.file == norm);
  diags.sort();
  diags.dedup();
  Ok(diags)
}

/// Resolve all valid `<id>#<slug>` `proof-ref:` links inside `rel_path` to their target proof
/// Markdown file and 1-based `##` theorem heading line.
///
/// # Errors
///
/// Returns `LintError` if `rel_path` or a proof corpus document fails UTF-8 decoding.
pub fn resolve_proof_links_in_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel_path: &str,
) -> Result<Vec<ProofRefLink>, LintError> {
  rules::proof_links::resolve_proof_links_in_file(vfs, cfg, rel_path)
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
