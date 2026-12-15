//! Pure Stratum `S0` static verification kernel operating strictly over in-memory/disk `RepoVfs`
//! snapshots (zero Git subprocesses and zero binary-symbol parsers).

#![forbid(unsafe_code)]

pub mod config;
pub mod diagnostics;
pub mod lang;
pub mod rules;
pub mod topology;
pub mod vfs;

mod tarjan;

use std::collections::BTreeSet;

use self::config::{
  RepoLintConfig,
  filter_and_check_baseline,
  load_config_from_vfs,
  load_non_py_baseline_from_vfs,
};
use self::diagnostics::{Diagnostic, LintError, normalize_rel_path};
pub use self::rules::CheckDomain;
use self::vfs::RepoVfs;

/// Load policy and optional waiver manifests from `vfs` and execute all pure `S0` analyzers.
///
/// # Errors
///
/// Returns `LintError` if policy/waiver manifests or repository files fail decoding.
pub fn check_vfs(vfs: &RepoVfs) -> Result<Vec<Diagnostic>, LintError> {
  let cfg = load_config_from_vfs(vfs)?;
  let baseline = load_non_py_baseline_from_vfs(vfs, &cfg.general.baseline_path)?;
  let raw_diags = check_vfs_raw(vfs, &cfg)?;
  Ok(filter_and_check_baseline(raw_diags, &baseline, &cfg.general.baseline_path))
}

/// Execute all pure `S0` analyzers against `vfs` using an already-parsed `RepoLintConfig`.
///
/// # Errors
///
/// Returns `LintError` if any repository file cannot be read or parsed.
pub fn check_vfs_raw(vfs: &RepoVfs, cfg: &RepoLintConfig) -> Result<Vec<Diagnostic>, LintError> {
  check_vfs_domains(vfs, cfg, &CheckDomain::all_set())
}

/// Execute only the selected `domains` of pure `S0` analyzers against `vfs`.
///
/// # Errors
///
/// Returns `LintError` if any inspected repository file cannot be read or parsed.
pub fn check_vfs_domains(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  domains: &BTreeSet<CheckDomain>,
) -> Result<Vec<Diagnostic>, LintError> {
  let mut raw_diags = Vec::new();
  if domains.contains(&CheckDomain::Topology) {
    raw_diags.extend(topology::check_topology(vfs, cfg)?);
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
  cfg: &RepoLintConfig,
  rel_path: &str,
) -> Result<Vec<Diagnostic>, LintError> {
  let norm = normalize_rel_path(rel_path);
  if !vfs.is_file(&norm) {
    return Ok(Vec::new());
  }
  let mut diags = topology::check_topology_file(vfs, cfg, &norm)?;
  diags.extend(lang::check_language_file(vfs, cfg, &norm)?);
  diags.retain(|diag| diag.file == norm);
  diags.sort();
  diags.dedup();
  Ok(diags)
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
