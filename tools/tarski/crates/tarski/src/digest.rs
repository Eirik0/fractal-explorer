//! Unified `S0` AST surface, import, constant, governance, S1 radar, and Markdown digest extractor.

mod constants;
mod python;
mod roadmap;
mod surface;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tarski_core::config::{DEFAULT_CONFIG_NAME, TarskiConfig, has_extension, parse_config};
use tarski_core::diagnostics::{RepoPath, TarskiError, normalize_relative_path};
use tarski_core::vfs::{IgnorePolicy, RepoVfs};

use self::constants::{ExtractedConstant, extract_rust_constants, extract_ts_constants};
use self::python::{analyze_python_surface, extract_python_constants};
use self::roadmap::extract_active_roadmap_sections;
use self::surface::{analyze_rust_surface, analyze_ts_surface};
use crate::metrics::{
  S0_S2_RADAR_LINE_THRESHOLD,
  S1_PROD_RADAR_LINE_THRESHOLD,
  collect_near_ceiling_dirs,
  collect_s0_s2_large_modules,
  collect_s1_large_prod_modules,
  is_s0_s2_radar_candidate,
  is_s1_radar_candidate,
};
use crate::repo_io::{
  discover_repo_files,
  load_config,
  read_git_blobs_at_rev,
  read_utf8,
  run_git_stdout,
  validate_git_ref,
};

const MINIMAL_DIGEST_POLICY_TOML: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"
";

#[derive(Debug, Default, Deserialize)]
struct DigestRequest {
  #[serde(default)]
  file_pairs: Vec<FilePairInput>,
  #[serde(default)]
  constant_files: Vec<ConstantFileInput>,
  #[serde(default)]
  roadmap_files: Vec<RoadmapFileInput>,
  #[serde(default)]
  target_rev: String,
  #[serde(default)]
  workspace_crates: BTreeSet<String>,
}

#[derive(Debug, Deserialize)]
struct FilePairInput {
  path: String,
  role: String,
  #[serde(default)]
  base_text: String,
  #[serde(default)]
  target_text: String,
}

#[derive(Debug, Deserialize)]
struct ConstantFileInput {
  path: String,
  text: String,
}

#[derive(Debug, Deserialize)]
struct RoadmapFileInput {
  heading_level: u8,
  heading_prefix: String,
  text: String,
}

#[derive(Debug, Default, Serialize)]
struct DigestResponse {
  signature_deltas: Vec<String>,
  added_signatures: Vec<String>,
  added_imports: Vec<String>,
  governance_delta: BTreeMap<String, i64>,
  constants: Vec<ExtractedConstant>,
  roadmap_horizon: String,
  s1_large_prod_modules: Vec<String>,
  near_ceiling_dirs: Vec<String>,
  s0_s2_large_modules: Vec<String>,
}

#[derive(Default)]
struct DigestRadars {
  s1_large_prod_modules: Vec<String>,
  near_ceiling_dirs: Vec<String>,
  s0_s2_large_modules: Vec<String>,
}

pub(crate) fn run_digest_json(
  repo_root: &Path,
  request_json: &str,
  repo_workspace_crates: &BTreeSet<String>,
) -> Result<String, TarskiError> {
  let mut request: DigestRequest = serde_json::from_str(request_json).map_err(|error| {
    TarskiError::Parse { path: RepoPath::new("digest-request.json"), message: error.to_string() }
  })?;
  request.workspace_crates = request
    .workspace_crates
    .into_iter()
    .map(|name| name.replace('-', "_"))
    .chain(repo_workspace_crates.iter().map(|name| name.replace('-', "_")))
    .collect();
  let repo_config = load_digest_repo_config(repo_root);
  let empty_allowed = BTreeSet::new();
  let allowed_suppressions = repo_config
    .as_ref()
    .map_or(&empty_allowed, |config| &config.topology.allowed_suppression_paths);
  let mut response = evaluate_digest(&request, allowed_suppressions);
  let radars = collect_digest_radars(repo_root, repo_config.as_ref(), &request);
  response.s1_large_prod_modules = radars.s1_large_prod_modules;
  response.near_ceiling_dirs = radars.near_ceiling_dirs;
  response.s0_s2_large_modules = radars.s0_s2_large_modules;
  serde_json::to_string(&response).map_err(|error| TarskiError::Parse {
    path: RepoPath::new("digest-response.json"),
    message: error.to_string(),
  })
}

fn evaluate_digest(
  request: &DigestRequest,
  allowed_suppression_paths: &BTreeSet<RepoPath>,
) -> DigestResponse {
  let mut accumulator = DigestAccumulator::default();

  for pair in &request.file_pairs {
    let norm = normalize_relative_path(&pair.path);
    process_file_pair(
      &norm,
      pair,
      &request.workspace_crates,
      allowed_suppression_paths,
      &mut accumulator,
    );
  }

  accumulator.governance_totals.retain(|_, delta| *delta != 0);
  let mut constants = Vec::new();
  for cf in &request.constant_files {
    let norm = normalize_relative_path(&cf.path);
    if has_extension(&norm, "rs") {
      constants.extend(extract_rust_constants(&norm, &cf.text));
    } else if has_extension(&norm, "ts") {
      constants.extend(extract_ts_constants(&norm, &cf.text));
    } else if has_extension(&norm, "py") {
      constants.extend(extract_python_constants(&norm, &cf.text));
    }
  }

  let mut roadmap_blocks = Vec::new();
  for rf in &request.roadmap_files {
    roadmap_blocks.extend(extract_active_roadmap_sections(
      &rf.text,
      rf.heading_level,
      &rf.heading_prefix,
    ));
  }

  DigestResponse {
    signature_deltas: accumulator.signature_deltas,
    added_signatures: accumulator.added_signatures,
    added_imports: accumulator.added_imports,
    governance_delta: accumulator.governance_totals,
    constants,
    roadmap_horizon: roadmap_blocks.join("\n\n"),
    s1_large_prod_modules: Vec::new(),
    near_ceiling_dirs: Vec::new(),
    s0_s2_large_modules: Vec::new(),
  }
}

fn collect_digest_radars(
  repo_root: &Path,
  repo_config: Option<&TarskiConfig>,
  request: &DigestRequest,
) -> DigestRadars {
  let Some(config) = repo_config else {
    return DigestRadars::default();
  };
  let mut s1_counts: BTreeMap<RepoPath, usize> = BTreeMap::new();
  let mut s0_s2_counts: BTreeMap<RepoPath, usize> = BTreeMap::new();
  let mut all_files: BTreeSet<RepoPath> = BTreeSet::new();

  if request.target_rev.is_empty() {
    let ignore_policy = IgnorePolicy::from_use_gitignore(config.general.use_gitignore);
    if let Ok(files) = discover_repo_files(repo_root, ignore_policy) {
      all_files.extend(files.iter().cloned());
      let radar_files: Vec<_> = files
        .iter()
        .filter(|path| {
          is_s1_radar_candidate(config, path) || is_s0_s2_radar_candidate(config, path)
        })
        .cloned()
        .collect();
      if let Ok(vfs) = RepoVfs::from_disk_paths(repo_root, &radar_files) {
        if let Ok(on_disk) = collect_s1_large_prod_modules(&vfs, config) {
          for (lines, path) in on_disk {
            s1_counts.insert(path, lines);
          }
        }
        if let Ok(on_disk) = collect_s0_s2_large_modules(&vfs, config) {
          for (lines, path) in on_disk {
            s0_s2_counts.insert(path, lines);
          }
        }
      }
    }
    for pair in &request.file_pairs {
      let Ok(path) = RepoPath::try_new(&pair.path) else {
        continue;
      };
      if !pair.target_text.is_empty() {
        all_files.insert(path.clone());
      }
      let lines = pair.target_text.lines().count();
      if is_s1_radar_candidate(config, &path) {
        update_radar_count(&mut s1_counts, &path, lines, S1_PROD_RADAR_LINE_THRESHOLD);
      }
      if is_s0_s2_radar_candidate(config, &path) {
        update_radar_count(&mut s0_s2_counts, &path, lines, S0_S2_RADAR_LINE_THRESHOLD);
      }
    }
  } else if let Some((rev_files, rev_s1, rev_s0_s2)) =
    collect_radars_at_git_rev(repo_root, config, &request.target_rev)
  {
    all_files.extend(rev_files);
    s1_counts = rev_s1;
    s0_s2_counts = rev_s0_s2;
  }

  let file_vec: Vec<RepoPath> = all_files.into_iter().collect();
  let cap = config.general.max_dir_stems;
  let near_ceiling_dirs = collect_near_ceiling_dirs(&file_vec, config)
    .into_iter()
    .map(|(count, dir)| format!("{dir} ({count}/{cap} stems)"))
    .collect();

  DigestRadars {
    s1_large_prod_modules: format_large_module_rows(s1_counts),
    near_ceiling_dirs,
    s0_s2_large_modules: format_large_module_rows(s0_s2_counts),
  }
}

fn update_radar_count(
  counts: &mut BTreeMap<RepoPath, usize>,
  path: &RepoPath,
  lines: usize,
  threshold: usize,
) {
  if lines > threshold {
    counts.insert(path.clone(), lines);
  } else {
    counts.remove(path);
  }
}

fn format_large_module_rows(counts: BTreeMap<RepoPath, usize>) -> Vec<String> {
  let mut rows: Vec<(usize, RepoPath)> =
    counts.into_iter().map(|(path, lines)| (lines, path)).collect();
  rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
  rows.into_iter().map(|(lines, path)| format!("{path} ({lines} lines)")).collect()
}

type RevRadarData = (Vec<RepoPath>, BTreeMap<RepoPath, usize>, BTreeMap<RepoPath, usize>);

fn collect_radars_at_git_rev(
  repo_root: &Path,
  config: &TarskiConfig,
  target_rev: &str,
) -> Option<RevRadarData> {
  validate_git_ref(target_rev).ok()?;
  let raw_tree =
    run_git_stdout(repo_root, &["ls-tree", "-r", "-z", "--name-only", target_rev]).ok()?;
  let rev_files: Vec<RepoPath> =
    raw_tree.split('\0').filter_map(|entry| RepoPath::try_new(entry).ok()).collect();
  let candidates: Vec<RepoPath> = rev_files
    .iter()
    .filter(|path| is_s1_radar_candidate(config, path) || is_s0_s2_radar_candidate(config, path))
    .cloned()
    .collect();
  let blobs = read_git_blobs_at_rev(repo_root, target_rev, &candidates).ok()?;
  let mut s1_counts = BTreeMap::new();
  let mut s0_s2_counts = BTreeMap::new();
  for (path, text) in blobs {
    let lines = text.lines().count();
    if is_s1_radar_candidate(config, &path) && lines > S1_PROD_RADAR_LINE_THRESHOLD {
      s1_counts.insert(path, lines);
    } else if is_s0_s2_radar_candidate(config, &path) && lines > S0_S2_RADAR_LINE_THRESHOLD {
      s0_s2_counts.insert(path, lines);
    }
  }
  Some((rev_files, s1_counts, s0_s2_counts))
}

fn load_digest_repo_config(repo_root: &Path) -> Option<TarskiConfig> {
  if repo_root.join(DEFAULT_CONFIG_NAME).is_file() {
    return load_config(repo_root).ok();
  }
  let project_path = repo_root.join("project.toml");
  if project_path.is_file()
    && let Ok(project_raw) = read_utf8(&project_path)
  {
    return parse_config(
      MINIMAL_DIGEST_POLICY_TOML,
      Some((&RepoPath::new("project.toml"), &project_raw)),
    )
    .ok();
  }
  None
}

#[derive(Default)]
struct DigestAccumulator {
  signature_deltas: Vec<String>,
  added_signatures: Vec<String>,
  added_imports: Vec<String>,
  governance_totals: BTreeMap<String, i64>,
}

fn process_file_pair(
  norm: &str,
  pair: &FilePairInput,
  workspace_crates: &BTreeSet<String>,
  allowed_suppression_paths: &BTreeSet<RepoPath>,
  accumulator: &mut DigestAccumulator,
) {
  let include_signatures = pair.role == "prod";
  let include_imports = matches!(pair.role.as_str(), "prod" | "test");
  let include_governance =
    matches!(pair.role.as_str(), "prod" | "config") && !has_extension(norm, "md");

  if has_extension(norm, "rs") {
    let base = analyze_rust_surface(&pair.base_text, include_signatures, workspace_crates);
    let target = analyze_rust_surface(&pair.target_text, include_signatures, workspace_crates);
    record_set_deltas(
      (norm, &pair.role, include_imports),
      (&base.signatures, &target.signatures),
      (&base.imports, &target.imports),
      accumulator,
    );
    if include_governance {
      merge_governance_delta(
        &mut accumulator.governance_totals,
        &base.governance,
        &target.governance,
      );
    }
  } else if has_extension(norm, "ts") {
    let base = analyze_ts_surface(norm, &pair.base_text, include_signatures);
    let target = analyze_ts_surface(norm, &pair.target_text, include_signatures);
    record_set_deltas(
      (norm, &pair.role, include_imports),
      (&base.signatures, &target.signatures),
      (&base.imports, &target.imports),
      accumulator,
    );
    if include_governance {
      merge_governance_delta(
        &mut accumulator.governance_totals,
        &base.governance,
        &target.governance,
      );
    }
  } else if has_extension(norm, "py") {
    let allow_report_any = allowed_suppression_paths.contains(norm);
    let base = analyze_python_surface(&pair.base_text, &pair.role, allow_report_any);
    let target = analyze_python_surface(&pair.target_text, &pair.role, allow_report_any);
    record_set_deltas(
      (norm, &pair.role, include_imports),
      (&base.signatures, &target.signatures),
      (&base.imports, &target.imports),
      accumulator,
    );
    if include_imports {
      merge_governance_delta(
        &mut accumulator.governance_totals,
        &base.governance,
        &target.governance,
      );
    }
  } else if include_governance {
    update_config_governance(
      norm,
      &pair.base_text,
      &pair.target_text,
      &mut accumulator.governance_totals,
    );
  }
}

fn record_set_deltas(
  meta: (&str, &str, bool),
  signatures: (&BTreeSet<String>, &BTreeSet<String>),
  imports: (&BTreeSet<String>, &BTreeSet<String>),
  accumulator: &mut DigestAccumulator,
) {
  let (norm, role, include_imports) = meta;
  for removed in signatures.0.difference(signatures.1) {
    accumulator.signature_deltas.push(format!("- {norm} :: {removed}"));
  }
  for added in signatures.1.difference(signatures.0) {
    accumulator.signature_deltas.push(format!("+ {norm} :: {added}"));
    accumulator.added_signatures.push(format!("{norm} :: {added}"));
  }
  if include_imports {
    for import in imports.1.difference(imports.0) {
      accumulator.added_imports.push(format!("[{role}] {norm} -> {import}"));
    }
  }
}

fn merge_governance_delta(
  totals: &mut BTreeMap<String, i64>,
  base: &BTreeMap<String, i64>,
  target: &BTreeMap<String, i64>,
) {
  let keys: BTreeSet<&String> = base.keys().chain(target.keys()).collect();
  for key in keys {
    let delta = target.get(key).copied().unwrap_or(0) - base.get(key).copied().unwrap_or(0);
    if delta != 0 {
      *totals.entry(key.clone()).or_insert(0) += delta;
    }
  }
}

fn update_config_governance(
  norm: &str,
  base_text: &str,
  target_text: &str,
  governance_totals: &mut BTreeMap<String, i64>,
) {
  if norm.ends_with("mutants.toml") {
    let delta = count_mutants_exclusions(target_text) - count_mutants_exclusions(base_text);
    if delta != 0 {
      *governance_totals.entry("mutants_exclusions".to_owned()).or_insert(0) += delta;
    }
  } else if norm.starts_with("tools/dictionaries/") && has_extension(norm, "txt") {
    let delta = count_nonempty_lines(target_text) - count_nonempty_lines(base_text);
    if delta != 0 {
      *governance_totals.entry("dictionary_entries".to_owned()).or_insert(0) += delta;
    }
  }
}

fn count_mutants_exclusions(raw: &str) -> i64 {
  if raw.trim().is_empty() {
    return 0;
  }
  let Ok(value) = toml::from_str::<toml::Value>(raw) else {
    return 0;
  };
  let Some(table) = value.as_table() else {
    return 0;
  };
  table
    .iter()
    .filter(|(k, _)| k.starts_with("exclude_"))
    .map(|(_, v)| v.as_array().map_or(1, |array| i64::try_from(array.len()).unwrap_or(0)))
    .sum()
}

fn count_nonempty_lines(raw: &str) -> i64 {
  i64::try_from(raw.lines().filter(|ln| !ln.trim().is_empty()).count()).unwrap_or(0)
}

#[cfg(test)]
#[path = "digest_test.rs"]
mod tests;
