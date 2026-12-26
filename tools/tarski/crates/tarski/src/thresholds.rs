//! Anti-ratchet PR gate rejecting `S0` ceiling relaxations or new waivers when `S1` changes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use tarski_core::config::{
  DEFAULT_CONFIG_NAME,
  Stratum,
  TarskiConfig,
  ThresholdSpec,
  classify_stratum,
  extract_allowed_suppression_paths,
  extract_binary_asset_extensions,
  parse_waiver_set,
  strip_jsonc_comments,
};
use tarski_core::diagnostics::{Diagnostic, RepoPath, TarskiError};

use crate::repo_io::{read_git_blobs_at_rev, read_utf8, run_git_stdout, validate_git_ref};

pub(crate) fn check_thresholds(
  repo_root: &Path,
  config: &TarskiConfig,
  base_override: Option<&str>,
) -> Result<Vec<Diagnostic>, TarskiError> {
  let base_ref = resolve_threshold_base_ref(base_override)?;
  let diff_range = format!("{base_ref}...HEAD");
  let committed = run_git_stdout(
    repo_root,
    &["diff", "--name-only", "--no-renames", "-z", "--end-of-options", &diff_range],
  )?;
  let worktree = run_git_stdout(
    repo_root,
    &["diff", "--name-only", "--no-renames", "-z", "--end-of-options", "HEAD"],
  )?;
  let untracked = run_git_stdout(repo_root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
  let changed: BTreeSet<RepoPath> = committed
    .split('\0')
    .chain(worktree.split('\0'))
    .chain(untracked.split('\0'))
    .filter_map(|segment| RepoPath::try_new(segment).ok())
    .collect();

  let touches_s1 = changed
    .iter()
    .any(|path| classify_stratum(&config.targets, path.as_str()) == Some(Stratum::S1));
  if !touches_s1 {
    return Ok(Vec::new());
  }

  let base_blobs = read_base_blobs(repo_root, &base_ref, config)?;
  let mut diagnostics = Vec::new();
  for spec in &config.thresholds {
    compare_threshold_spec(repo_root, &base_blobs, spec, &mut diagnostics)?;
  }
  compare_waivers_and_suppressions(repo_root, &base_ref, &base_blobs, config, &mut diagnostics)?;
  Ok(diagnostics)
}

fn resolve_threshold_base_ref(base_override: Option<&str>) -> Result<String, TarskiError> {
  if let Some(explicit) = base_override {
    validate_git_ref(explicit)?;
    return Ok(explicit.to_owned());
  }
  if let Ok(gh_base) = std::env::var("GITHUB_BASE_REF") {
    let trimmed = gh_base.trim();
    if !trimmed.is_empty() {
      validate_git_ref(trimmed)?;
      return Ok(format!("origin/{trimmed}"));
    }
  }
  Ok("origin/main".to_owned())
}

fn read_base_blobs(
  repo_root: &Path,
  base_ref: &str,
  config: &TarskiConfig,
) -> Result<BTreeMap<RepoPath, String>, TarskiError> {
  let mut paths: BTreeSet<RepoPath> = BTreeSet::from([
    config.general.waivers_path.clone(),
    RepoPath::new(DEFAULT_CONFIG_NAME),
    config.general.project_manifest_path.clone(),
  ]);
  for spec in &config.thresholds {
    paths.insert(spec.file.clone());
  }
  let ordered: Vec<RepoPath> = paths.into_iter().collect();
  read_git_blobs_at_rev(repo_root, base_ref, &ordered)
}

fn compare_threshold_spec(
  repo_root: &Path,
  base_blobs: &BTreeMap<RepoPath, String>,
  spec: &ThresholdSpec,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let Some(base_raw) = base_blobs.get(&spec.file) else {
    return Ok(());
  };
  let current_path = repo_root.join(&spec.file);
  if !current_path.is_file() {
    diagnostics.push(Diagnostic::error(
      &spec.file,
      1,
      "threshold-relaxation",
      format!("PR touches Stratum S1 and deletes threshold config '{}'.", spec.file),
    ));
    return Ok(());
  }
  let current_raw = read_utf8(&current_path)?;
  let base_json = parse_config_as_json(&spec.file, &spec.format, base_raw)?;
  let current_json = parse_config_as_json(&spec.file, &spec.format, &current_raw)?;

  for key in &spec.keys {
    let Some(base_number) = lookup_dotted_number(&base_json, key) else {
      continue;
    };
    if is_threshold_rule_disabled(&current_json, key) {
      diagnostics.push(Diagnostic::error(
        &spec.file,
        1,
        "threshold-relaxation",
        format!(
          "PR touches Stratum S1 and disables threshold rule for '{}' key '{}'.",
          spec.file, key
        ),
      ));
      continue;
    }
    match lookup_dotted_number(&current_json, key) {
      None => {
        diagnostics.push(Diagnostic::error(
          &spec.file,
          1,
          "threshold-relaxation",
          format!(
            "PR touches Stratum S1 and removes threshold '{}' key '{}' (was {base_number}).",
            spec.file, key
          ),
        ));
      }
      Some(current_number) if base_number > 0.0 && current_number <= 0.0 => {
        diagnostics.push(Diagnostic::error(
          &spec.file,
          1,
          "threshold-relaxation",
          format!(
            "PR touches Stratum S1 and disables positive threshold '{}' key '{}' via non-positive value {current_number} (was {base_number}).",
            spec.file, key
          ),
        ));
      }
      Some(current_number) if current_number > base_number => {
        diagnostics.push(Diagnostic::error(
          &spec.file,
          1,
          "threshold-relaxation",
          format!(
            "PR touches Stratum S1 and relaxes '{}' key '{}' from {base_number} to {current_number}.",
            spec.file, key
          ),
        ));
      }
      Some(_) => {}
    }
  }
  Ok(())
}

fn parse_config_as_json(
  file: &RepoPath,
  format: &str,
  raw: &str,
) -> Result<serde_json::Value, TarskiError> {
  if format == "toml" {
    let value: toml::Value = toml::from_str(raw)
      .map_err(|error| TarskiError::Parse { path: file.clone(), message: error.to_string() })?;
    serde_json::to_value(value)
      .map_err(|error| TarskiError::Parse { path: file.clone(), message: error.to_string() })
  } else {
    let cleaned = strip_jsonc_comments(raw);
    serde_json::from_str(&cleaned)
      .map_err(|error| TarskiError::Parse { path: file.clone(), message: error.to_string() })
  }
}

fn is_threshold_rule_disabled(current_json: &serde_json::Value, key: &str) -> bool {
  let Some((rule_prefix, _)) = key.split_once(".1.") else {
    return false;
  };
  let direct = lookup_dotted_value(current_json, rule_prefix);
  let element_zero = lookup_dotted_value(current_json, &format!("{rule_prefix}.0"));
  direct.is_some_and(is_off_severity_value) || element_zero.is_some_and(is_off_severity_value)
}

fn is_off_severity_value(value: &serde_json::Value) -> bool {
  value.as_str().is_some_and(|s| s.eq_ignore_ascii_case("off")) || value.as_u64() == Some(0)
}

fn lookup_dotted_number(root: &serde_json::Value, dotted: &str) -> Option<f64> {
  lookup_dotted_value(root, dotted).and_then(serde_json::Value::as_f64)
}

fn lookup_dotted_value<'a>(
  root: &'a serde_json::Value,
  dotted: &str,
) -> Option<&'a serde_json::Value> {
  let mut current = root;
  for segment in dotted.split('.') {
    if let Ok(index) = segment.parse::<usize>() {
      current = current.as_array()?.get(index)?;
    } else {
      current = current.as_object()?.get(segment)?;
    }
  }
  Some(current)
}

fn compare_waivers_and_suppressions(
  repo_root: &Path,
  base_ref: &str,
  base_blobs: &BTreeMap<RepoPath, String>,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let waiver_file = &config.general.waivers_path;
  let current_waiver_path = repo_root.join(waiver_file);
  let old_waivers_raw = base_blobs.get(waiver_file);
  let old_config_raw = base_blobs.get(DEFAULT_CONFIG_NAME);
  let project_path = &config.general.project_manifest_path;
  let old_project_raw = base_blobs.get(project_path);

  if current_waiver_path.is_file()
    && (old_waivers_raw.is_some() || old_config_raw.is_some() || old_project_raw.is_some())
  {
    let old_waivers = match old_waivers_raw {
      Some(raw) => parse_waiver_set(raw, waiver_file)?,
      None => BTreeSet::new(),
    };
    let new_waivers = parse_waiver_set(&read_utf8(&current_waiver_path)?, waiver_file)?;
    let added_waivers: Vec<&(RepoPath, String)> = new_waivers.difference(&old_waivers).collect();
    let renamed_new_to_old = if !added_waivers.is_empty() && !old_waivers.is_empty() {
      collect_renamed_paths(repo_root, base_ref)?
    } else {
      BTreeMap::new()
    };
    for (file, rule) in added_waivers {
      if let Some(old_file) = renamed_new_to_old.get(file)
        && old_waivers.contains(&(old_file.clone(), rule.clone()))
        && !new_waivers.contains(&(old_file.clone(), rule.clone()))
      {
        continue;
      }
      diagnostics.push(Diagnostic::error(
        waiver_file,
        1,
        "threshold-relaxation",
        format!("PR touches Stratum S1 and adds {waiver_file} waiver '{file}' -> '{rule}'."),
      ));
    }
  }

  if old_config_raw.is_some() || old_project_raw.is_some() {
    compare_allowed_suppression_paths(repo_root, base_ref, base_blobs, config, diagnostics)?;
  }
  if let Some(base_config_raw) = old_config_raw {
    compare_binary_asset_extensions(base_config_raw, config, diagnostics);
  }
  Ok(())
}

fn compare_binary_asset_extensions(
  old_config_raw: &str,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let old_extensions = extract_binary_asset_extensions(old_config_raw);
  let current_extensions = config.general.normalized_binary_asset_extensions();
  let default_config_path = RepoPath::new(DEFAULT_CONFIG_NAME);
  for added in current_extensions.difference(&old_extensions) {
    diagnostics.push(Diagnostic::error(
      &default_config_path,
      1,
      "threshold-relaxation",
      format!("PR touches Stratum S1 and adds binary_asset_extensions entry '.{added}'."),
    ));
  }
}

fn compare_allowed_suppression_paths(
  repo_root: &Path,
  base_ref: &str,
  base_blobs: &BTreeMap<RepoPath, String>,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let project_path = &config.general.project_manifest_path;
  let mut old_suppressions = BTreeSet::new();
  if let Some(raw) = base_blobs.get(DEFAULT_CONFIG_NAME) {
    old_suppressions.extend(extract_allowed_suppression_paths(raw));
  }
  if let Some(raw) = base_blobs.get(project_path) {
    old_suppressions.extend(extract_allowed_suppression_paths(raw));
  }
  let added_suppressions: Vec<&RepoPath> =
    config.topology.allowed_suppression_paths.difference(&old_suppressions).collect();
  if added_suppressions.is_empty() {
    return Ok(());
  }
  let renamed_new_to_old = if old_suppressions.is_empty() {
    BTreeMap::new()
  } else {
    collect_renamed_paths(repo_root, base_ref)?
  };
  let current_project_suppressions = read_utf8(&repo_root.join(project_path))
    .map_or_default(|raw| extract_allowed_suppression_paths(&raw));
  let default_config_path = RepoPath::new(DEFAULT_CONFIG_NAME);
  for added in added_suppressions {
    if let Some(old_file) = renamed_new_to_old.get(added)
      && old_suppressions.contains(old_file)
      && !config.topology.allowed_suppression_paths.contains(old_file)
    {
      continue;
    }
    let attributed_file = if current_project_suppressions.contains(added) {
      project_path
    } else {
      &default_config_path
    };
    diagnostics.push(Diagnostic::error(
      attributed_file,
      1,
      "threshold-relaxation",
      format!("PR touches Stratum S1 and adds allowed_suppression_paths entry '{added}'."),
    ));
  }
  Ok(())
}

fn collect_renamed_paths(
  repo_root: &Path,
  base_ref: &str,
) -> Result<BTreeMap<RepoPath, RepoPath>, TarskiError> {
  let merge_base = run_git_stdout(repo_root, &["merge-base", "--end-of-options", base_ref, "HEAD"])
    .map_or_else(
      |_| base_ref.to_owned(),
      |out| {
        let trimmed = out.trim();
        if trimmed.is_empty() { base_ref.to_owned() } else { trimmed.to_owned() }
      },
    );
  let cached = run_git_stdout(
    repo_root,
    &[
      "diff",
      "--cached",
      "--find-renames",
      "--diff-filter=R",
      "--name-status",
      "-z",
      "--end-of-options",
      &merge_base,
    ],
  )?;
  Ok(parse_rename_status_nul(&cached))
}

fn parse_rename_status_nul(raw: &str) -> BTreeMap<RepoPath, RepoPath> {
  let mut map = BTreeMap::new();
  let mut parts = raw.split('\0').filter(|segment| !segment.is_empty());
  while let Some(status) = parts.next() {
    if status.starts_with('R')
      && let (Some(old_path), Some(new_path)) = (parts.next(), parts.next())
      && let (Ok(old_repo), Ok(new_repo)) =
        (RepoPath::try_new(old_path), RepoPath::try_new(new_path))
    {
      map.insert(new_repo, old_repo);
    }
  }
  map
}

#[cfg(test)]
#[path = "thresholds_test.rs"]
mod tests;
