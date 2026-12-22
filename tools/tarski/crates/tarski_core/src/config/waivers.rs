//! Rule waiver file parsing (`tarski_waivers.toml`), diagnostic filtering, and stale-waiver
//! detection.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::diagnostics::{Diagnostic, LintError, RepoPath};
use crate::vfs::RepoVfs;

pub const STALE_WAIVER_RULE: &str = "stale-waiver";
pub(super) const DEFAULT_WAIVERS_PATH: &str = "tarski_waivers.toml";

pub type WaiverMap = BTreeMap<RepoPath, BTreeSet<String>>;
pub type WaiverSet = BTreeSet<(RepoPath, String)>;

/// Load all rule waivers from `waivers_path` inside `vfs`, if present.
///
/// # Errors
///
/// Returns `LintError` when an existing waiver file is unreadable or invalid TOML.
pub fn load_waivers_from_vfs(
  vfs: &RepoVfs,
  waivers_path: &RepoPath,
) -> Result<WaiverMap, LintError> {
  if !vfs.is_file(waivers_path) {
    return Ok(BTreeMap::new());
  }
  let raw = vfs.read_utf8(waivers_path)?;
  parse_waivers(raw, waivers_path)
}

/// Parse all `(file, rule)` waiver pairs from `tarski_waivers.toml` text.
///
/// # Errors
///
/// Returns `LintError::Parse` when the waiver file is invalid TOML or contains an invalid path.
pub fn parse_waiver_set(raw_toml: &str, waivers_path: &RepoPath) -> Result<WaiverSet, LintError> {
  let map = parse_waivers(raw_toml, waivers_path)?;
  let mut set = BTreeSet::new();
  for (path, rules) in map {
    for rule in rules {
      set.insert((path.clone(), rule));
    }
  }
  Ok(set)
}

/// Parse all rule waiver entries from `tarski_waivers.toml` text across all languages.
///
/// # Errors
///
/// Returns `LintError::Parse` when the waiver file is invalid TOML or contains an invalid path.
pub fn parse_waivers(raw: &str, waivers_path: &RepoPath) -> Result<WaiverMap, LintError> {
  let doc: WaiverDocument = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: waivers_path.clone(), message: err.to_string() })?;
  let mut normalized: WaiverMap = BTreeMap::new();
  for (file, rules) in doc.entries {
    let path = RepoPath::try_new(&file)
      .map_err(|err| LintError::Parse { path: waivers_path.clone(), message: err.to_string() })?;
    if !rules.is_empty() {
      normalized.entry(path).or_default().extend(rules);
    }
  }
  Ok(normalized)
}

#[must_use]
pub fn filter_and_check_waivers(
  raw_diags: Vec<Diagnostic>,
  waivers: &WaiverMap,
  waivers_path: &RepoPath,
) -> Vec<Diagnostic> {
  let mut fired_by_target: BTreeMap<RepoPath, BTreeSet<String>> = BTreeMap::new();
  let mut active = Vec::new();
  for diag in raw_diags {
    let target = diag.waiver_key();
    fired_by_target.entry(target.clone()).or_default().insert(diag.rule.clone());
    let is_waived = waivers.get(target).is_some_and(|rules| rules.contains(&diag.rule));
    if !is_waived {
      active.push(diag);
    }
  }
  for (file, waived_rules) in waivers {
    let fired = fired_by_target.get(file);
    for rule in waived_rules {
      if !fired.is_some_and(|set| set.contains(rule)) {
        active.push(Diagnostic::error(
          file,
          1,
          STALE_WAIVER_RULE,
          format!("Stale waiver entry '{rule}' in {waivers_path}; remove unused rule waiver."),
        ));
      }
    }
  }
  active.sort();
  active.dedup();
  active
}

#[must_use]
pub fn filter_file_waivers(raw_diags: Vec<Diagnostic>, waivers: &WaiverMap) -> Vec<Diagnostic> {
  let mut active: Vec<Diagnostic> = raw_diags
    .into_iter()
    .filter(|diag| !waivers.get(diag.waiver_key()).is_some_and(|rules| rules.contains(&diag.rule)))
    .collect();
  active.sort();
  active.dedup();
  active
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct WaiverDocument {
  #[serde(default)]
  entries: BTreeMap<String, BTreeSet<String>>,
}

#[cfg(test)]
#[path = "waivers_test.rs"]
mod tests;
