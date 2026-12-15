//! Pure Stratum `S0` static verification kernel operating strictly over in-memory/disk `RepoVfs`
//! snapshots (zero Git subprocesses and zero binary-symbol parsers).

#![forbid(unsafe_code)]

pub mod config;
pub mod diagnostics;
pub mod hygiene;
pub mod outline;
pub mod topology;
pub mod vfs;

mod tarjan;

use self::config::{
  RepoLintConfig,
  filter_and_check_baseline,
  load_config_from_vfs,
  load_non_py_baseline_from_vfs,
};
use self::diagnostics::{Diagnostic, LintError};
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
  let mut raw_diags = Vec::new();
  raw_diags.extend(topology::check_topology(vfs, cfg)?);
  raw_diags.extend(outline::check_outline(vfs, cfg)?);
  raw_diags.extend(hygiene::check_hygiene(vfs, cfg)?);
  Ok(raw_diags)
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
