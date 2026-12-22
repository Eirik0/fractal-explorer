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
  parse_baseline_waiver_set,
  strip_jsonc_comments,
};
use tarski_core::diagnostics::{Diagnostic, LintError, RepoPath, normalize_rel_path};

use crate::repo_io::{read_git_blobs_at_rev, read_utf8, run_git_stdout, validate_git_ref};

pub(crate) fn check_thresholds(
  repo_root: &Path,
  cfg: &TarskiConfig,
  base_override: Option<&str>,
) -> Result<Vec<Diagnostic>, LintError> {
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
  let changed: BTreeSet<String> = committed
    .split('\0')
    .chain(worktree.split('\0'))
    .chain(untracked.split('\0'))
    .filter(|seg| !seg.is_empty())
    .map(normalize_rel_path)
    .collect();

  let touches_s1 =
    changed.iter().any(|path| classify_stratum(&cfg.targets, path) == Some(Stratum::S1));
  if !touches_s1 {
    return Ok(Vec::new());
  }

  let base_blobs = read_base_blobs(repo_root, &base_ref, cfg)?;
  let mut diags = Vec::new();
  for spec in &cfg.thresholds {
    compare_threshold_spec(repo_root, &base_blobs, spec, &mut diags)?;
  }
  compare_baseline_and_suppressions(repo_root, &base_ref, &base_blobs, cfg, &mut diags)?;
  Ok(diags)
}

fn resolve_threshold_base_ref(base_override: Option<&str>) -> Result<String, LintError> {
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
  cfg: &TarskiConfig,
) -> Result<BTreeMap<String, String>, LintError> {
  let mut paths: BTreeSet<String> = BTreeSet::from([
    cfg.general.baseline_path.as_str().to_owned(),
    DEFAULT_CONFIG_NAME.to_owned(),
    cfg.general.project_manifest_path.as_str().to_owned(),
  ]);
  for spec in &cfg.thresholds {
    paths.insert(spec.file.as_str().to_owned());
  }
  let ordered: Vec<String> = paths.into_iter().collect();
  read_git_blobs_at_rev(repo_root, base_ref, &ordered)
}

fn compare_threshold_spec(
  repo_root: &Path,
  base_blobs: &BTreeMap<String, String>,
  spec: &ThresholdSpec,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(base_raw) = base_blobs.get(spec.file.as_str()) else {
    return Ok(());
  };
  let cur_path = repo_root.join(&spec.file);
  if !cur_path.is_file() {
    diags.push(Diagnostic::error(
      &spec.file,
      1,
      "threshold-relaxation",
      format!("PR touches Stratum S1 and deletes threshold config '{}'.", spec.file),
    ));
    return Ok(());
  }
  let cur_raw = read_utf8(&cur_path)?;
  let base_json = parse_config_as_json(&spec.file, &spec.format, base_raw)?;
  let cur_json = parse_config_as_json(&spec.file, &spec.format, &cur_raw)?;

  for key in &spec.keys {
    let Some(base_num) = lookup_dotted_number(&base_json, key) else {
      continue;
    };
    if is_threshold_rule_disabled(&cur_json, key) {
      diags.push(Diagnostic::error(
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
    match lookup_dotted_number(&cur_json, key) {
      None => {
        diags.push(Diagnostic::error(
          &spec.file,
          1,
          "threshold-relaxation",
          format!(
            "PR touches Stratum S1 and removes threshold '{}' key '{}' (was {base_num}).",
            spec.file, key
          ),
        ));
      }
      Some(cur_num) if base_num > 0.0 && cur_num <= 0.0 => {
        diags.push(Diagnostic::error(
          &spec.file,
          1,
          "threshold-relaxation",
          format!(
            "PR touches Stratum S1 and disables positive threshold '{}' key '{}' via non-positive value {cur_num} (was {base_num}).",
            spec.file, key
          ),
        ));
      }
      Some(cur_num) if cur_num > base_num => {
        diags.push(Diagnostic::error(
          &spec.file,
          1,
          "threshold-relaxation",
          format!(
            "PR touches Stratum S1 and relaxes '{}' key '{}' from {base_num} to {cur_num}.",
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
) -> Result<serde_json::Value, LintError> {
  if format == "toml" {
    let val: toml::Value = toml::from_str(raw)
      .map_err(|err| LintError::Parse { path: file.clone(), message: err.to_string() })?;
    serde_json::to_value(val)
      .map_err(|err| LintError::Parse { path: file.clone(), message: err.to_string() })
  } else {
    let cleaned = strip_jsonc_comments(raw);
    serde_json::from_str(&cleaned)
      .map_err(|err| LintError::Parse { path: file.clone(), message: err.to_string() })
  }
}

fn is_threshold_rule_disabled(cur_json: &serde_json::Value, key: &str) -> bool {
  let Some((rule_prefix, _)) = key.split_once(".1.") else {
    return false;
  };
  let direct = lookup_dotted_value(cur_json, rule_prefix);
  let elem_zero = lookup_dotted_value(cur_json, &format!("{rule_prefix}.0"));
  direct.is_some_and(is_off_severity_value) || elem_zero.is_some_and(is_off_severity_value)
}

fn is_off_severity_value(val: &serde_json::Value) -> bool {
  val.as_str().is_some_and(|s| s.eq_ignore_ascii_case("off")) || val.as_u64() == Some(0)
}

fn lookup_dotted_number(root: &serde_json::Value, dotted: &str) -> Option<f64> {
  lookup_dotted_value(root, dotted).and_then(serde_json::Value::as_f64)
}

fn lookup_dotted_value<'a>(
  root: &'a serde_json::Value,
  dotted: &str,
) -> Option<&'a serde_json::Value> {
  let mut cur = root;
  for seg in dotted.split('.') {
    if let Ok(idx) = seg.parse::<usize>() {
      cur = cur.as_array()?.get(idx)?;
    } else {
      cur = cur.as_object()?.get(seg)?;
    }
  }
  Some(cur)
}

fn compare_baseline_and_suppressions(
  repo_root: &Path,
  base_ref: &str,
  base_blobs: &BTreeMap<String, String>,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let waiver_file = &cfg.general.baseline_path;
  let cur_waiver_path = repo_root.join(waiver_file);
  let old_base_raw = base_blobs.get(waiver_file.as_str());
  let old_cfg_raw = base_blobs.get(DEFAULT_CONFIG_NAME);
  let project_rel = &cfg.general.project_manifest_path;
  let old_proj_raw = base_blobs.get(project_rel.as_str());

  if cur_waiver_path.is_file()
    && (old_base_raw.is_some() || old_cfg_raw.is_some() || old_proj_raw.is_some())
  {
    let old_waivers = match old_base_raw {
      Some(raw) => parse_baseline_waiver_set(raw, waiver_file)?,
      None => BTreeSet::new(),
    };
    let new_waivers = parse_baseline_waiver_set(&read_utf8(&cur_waiver_path)?, waiver_file)?;
    let added_waivers: Vec<&(RepoPath, String)> = new_waivers.difference(&old_waivers).collect();
    let renamed_new_to_old = if !added_waivers.is_empty() && !old_waivers.is_empty() {
      collect_renamed_paths(repo_root, base_ref)?
    } else {
      BTreeMap::new()
    };
    for (file, rule) in added_waivers {
      if let Some(old_file) =
        renamed_new_to_old.get(file.as_str()).and_then(|old| RepoPath::try_new(old).ok())
        && old_waivers.contains(&(old_file.clone(), rule.clone()))
        && !new_waivers.contains(&(old_file, rule.clone()))
      {
        continue;
      }
      diags.push(Diagnostic::error(
        waiver_file,
        1,
        "threshold-relaxation",
        format!("PR touches Stratum S1 and adds {waiver_file} waiver '{file}' -> '{rule}'."),
      ));
    }
  }

  if old_cfg_raw.is_some() || old_proj_raw.is_some() {
    compare_allowed_suppression_paths(repo_root, base_ref, base_blobs, cfg, diags)?;
  }
  Ok(())
}

fn compare_allowed_suppression_paths(
  repo_root: &Path,
  base_ref: &str,
  base_blobs: &BTreeMap<String, String>,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let project_rel = &cfg.general.project_manifest_path;
  let mut old_suppressions = BTreeSet::new();
  if let Some(raw) = base_blobs.get(DEFAULT_CONFIG_NAME) {
    old_suppressions.extend(extract_allowed_suppression_paths(raw));
  }
  if let Some(raw) = base_blobs.get(project_rel.as_str()) {
    old_suppressions.extend(extract_allowed_suppression_paths(raw));
  }
  let added_suppressions: Vec<&String> =
    cfg.topology.allowed_suppression_paths.difference(&old_suppressions).collect();
  if added_suppressions.is_empty() {
    return Ok(());
  }
  let renamed_new_to_old = if old_suppressions.is_empty() {
    BTreeMap::new()
  } else {
    collect_renamed_paths(repo_root, base_ref)?
  };
  let cur_proj_suppressions = read_utf8(&repo_root.join(project_rel))
    .map_or_default(|raw| extract_allowed_suppression_paths(&raw));
  let default_cfg_path = RepoPath::new(DEFAULT_CONFIG_NAME);
  for added in added_suppressions {
    if let Some(old_file) = renamed_new_to_old.get(added)
      && old_suppressions.contains(old_file)
      && !cfg.topology.allowed_suppression_paths.contains(old_file)
    {
      continue;
    }
    let attr_file =
      if cur_proj_suppressions.contains(added) { project_rel } else { &default_cfg_path };
    diags.push(Diagnostic::error(
      attr_file,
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
) -> Result<BTreeMap<String, String>, LintError> {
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

fn parse_rename_status_nul(raw: &str) -> BTreeMap<String, String> {
  let mut map = BTreeMap::new();
  let mut parts = raw.split('\0').filter(|seg| !seg.is_empty());
  while let Some(status) = parts.next() {
    if status.starts_with('R')
      && let (Some(old_path), Some(new_path)) = (parts.next(), parts.next())
    {
      map.insert(normalize_rel_path(new_path), normalize_rel_path(old_path));
    }
  }
  map
}

#[cfg(test)]
#[path = "thresholds_test.rs"]
mod tests;
