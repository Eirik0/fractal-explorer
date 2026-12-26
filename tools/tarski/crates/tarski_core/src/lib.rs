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
  ContractSpec,
  DEFAULT_CONFIG_NAME,
  GOVERNED_MARKDOWN_DIRS,
  GOVERNED_MARKDOWN_ROOT_FILES,
  GeneralConfig,
  NamingConfig,
  ProjectIdentityConfig,
  ProofsConfig,
  ScopedNamingRule,
  TargetSpec,
  TarskiConfig,
  ThresholdSpec,
  TopologyConfig,
  WaiverMap,
  filter_and_check_waivers,
  filter_file_waivers,
  load_config_from_vfs,
  load_waivers_from_vfs,
};
pub use self::diagnostics::RepoPath;
use self::diagnostics::{
  Diagnostic,
  MAX_FIX_PASSES,
  TarskiError,
  apply_text_edits,
  normalize_relative_path,
  select_non_overlapping_edits,
};
pub use self::rules::{CheckDomain, ProofRefLink};
use self::vfs::{GITIGNORE_WATCH_GLOB, IGNORED_WALK_DIRS, RepoVfs};

/// Result of bounded fixed-point `TextEdit` convergence across a `RepoVfs` snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FixReport {
  pub updated_files: BTreeMap<RepoPath, String>,
  pub remaining_diagnostics: Vec<Diagnostic>,
  pub passes: usize,
}

/// Semantic inventory of repository inputs inspected by `tarski_core` analyzers, derived
/// exhaustively from `TarskiConfig` and leaf-owned analyzer constants.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WatchedInputs {
  pub exact_files: BTreeSet<RepoPath>,
  pub markdown_dirs: BTreeSet<RepoPath>,
  pub flat_dir_extensions: BTreeSet<(RepoPath, &'static str)>,
  pub tree_roots: BTreeSet<RepoPath>,
  pub workspace_wide_trees: bool,
  pub workspace_globs: BTreeSet<String>,
  pub target_path_globs: BTreeSet<String>,
  pub tree_filenames: &'static [&'static str],
  pub tree_extensions: Vec<&'static str>,
  pub ignored_dirs: &'static [&'static str],
}

/// Converge deterministic `Diagnostic::edits` across `domains` in `vfs` up to `MAX_FIX_PASSES`
/// passes without touching disk.
///
/// # Errors
///
/// Returns `TarskiError` if any inspected repository file or modified policy manifest fails
/// decoding or edit validation.
pub fn fix_vfs_domains(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  domains: &BTreeSet<CheckDomain>,
  waivers: &WaiverMap,
) -> Result<FixReport, TarskiError> {
  let mut working_vfs = vfs.clone();
  let mut active_config = config.clone();
  let mut updated_files = BTreeMap::new();
  let mut passes = 0usize;

  while passes < MAX_FIX_PASSES {
    let raw_diagnostics = check_vfs_domains(&working_vfs, &active_config, domains)?;
    let active_diagnostics = filter_file_waivers(raw_diagnostics, waivers);

    let mut by_file: BTreeMap<RepoPath, Vec<Diagnostic>> = BTreeMap::new();
    for diagnostic in &active_diagnostics {
      if !diagnostic.edits.is_empty() {
        by_file.entry(diagnostic.file.clone()).or_default().push(diagnostic.clone());
      }
    }

    let mut changed_in_pass = false;
    let mut manifest_changed = false;
    for (file, file_diagnostics) in &by_file {
      let current_source = working_vfs.read_utf8(file)?;
      let batch = select_non_overlapping_edits(current_source, file, file_diagnostics);
      if batch.is_empty() {
        continue;
      }
      let next_source = apply_text_edits(current_source, &batch)?;
      if next_source != current_source {
        if active_config.is_policy_manifest(file) {
          manifest_changed = true;
        }
        working_vfs = working_vfs.with_overlay(file, next_source.as_bytes().to_vec());
        updated_files.insert(file.clone(), next_source);
        changed_in_pass = true;
      }
    }

    if !changed_in_pass {
      return Ok(FixReport { updated_files, remaining_diagnostics: active_diagnostics, passes });
    }
    passes += 1;
    if manifest_changed && let Ok(reloaded) = load_config_from_vfs(&working_vfs) {
      active_config = reloaded;
    }
  }

  let final_raw = check_vfs_domains(&working_vfs, &active_config, domains)?;
  let remaining_diagnostics = filter_file_waivers(final_raw, waivers);
  Ok(FixReport { updated_files, remaining_diagnostics, passes })
}

/// Converge deterministic `Diagnostic::edits` for a single file `path` inside `vfs` up to
/// `MAX_FIX_PASSES` passes in `O(single_file)`.
///
/// # Errors
///
/// Returns `TarskiError` if `path` fails UTF-8 decoding, manifest parsing, or edit application.
pub fn fix_file_in_vfs(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  waivers: &WaiverMap,
) -> Result<(String, Vec<Diagnostic>), TarskiError> {
  if !vfs.is_file(path) {
    return Ok((String::new(), Vec::new()));
  }
  let mut working_vfs = vfs.clone();
  let mut active_config = config.clone();
  let is_manifest = active_config.is_policy_manifest(path);
  if is_manifest && let Ok(reloaded) = load_config_from_vfs(&working_vfs) {
    active_config = reloaded;
  }

  let mut current_source = working_vfs.read_utf8(path)?.to_owned();
  let mut passes = 0usize;
  while passes < MAX_FIX_PASSES {
    let active_diagnostics =
      filter_file_waivers(check_file(&working_vfs, &active_config, path)?, waivers);
    let batch = select_non_overlapping_edits(&current_source, path, &active_diagnostics);
    if batch.is_empty() {
      return Ok((current_source, active_diagnostics));
    }
    let next_source = apply_text_edits(&current_source, &batch)?;
    if next_source == current_source {
      return Ok((current_source, active_diagnostics));
    }
    current_source = next_source;
    working_vfs = working_vfs.with_overlay(path, current_source.as_bytes().to_vec());
    if is_manifest && let Ok(reloaded) = load_config_from_vfs(&working_vfs) {
      active_config = reloaded;
    }
    passes += 1;
  }

  let remaining = filter_file_waivers(check_file(&working_vfs, &active_config, path)?, waivers);
  Ok((current_source, remaining))
}

/// Load policy and optional waiver manifests from `vfs` and execute all pure `S0` analyzers.
///
/// # Errors
///
/// Returns `TarskiError` if policy/waiver manifests or repository files fail decoding.
pub fn check_vfs(vfs: &RepoVfs) -> Result<Vec<Diagnostic>, TarskiError> {
  let config = load_config_from_vfs(vfs)?;
  let waivers = load_waivers_from_vfs(vfs, &config.general.waivers_path)?;
  let raw_diagnostics = check_vfs_raw(vfs, &config)?;
  Ok(filter_and_check_waivers(raw_diagnostics, &waivers, &config.general.waivers_path))
}

/// Execute all pure `S0` analyzers against `vfs` using an already-parsed `TarskiConfig`.
///
/// # Errors
///
/// Returns `TarskiError` if any repository file cannot be read or parsed.
pub fn check_vfs_raw(vfs: &RepoVfs, config: &TarskiConfig) -> Result<Vec<Diagnostic>, TarskiError> {
  check_vfs_domains(vfs, config, &CheckDomain::all_set())
}

/// Execute only the selected `domains` of pure `S0` analyzers against `vfs`.
///
/// # Errors
///
/// Returns `TarskiError` if any inspected repository file cannot be read or parsed.
pub fn check_vfs_domains(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  domains: &BTreeSet<CheckDomain>,
) -> Result<Vec<Diagnostic>, TarskiError> {
  let run_topology = domains.contains(&CheckDomain::Topology);
  let run_rust = domains.contains(&CheckDomain::Rust);
  let mut raw_diagnostics = Vec::new();
  if run_topology {
    raw_diagnostics.extend(topology::check_topology_non_rust(vfs, config)?);
  }
  if run_topology || run_rust {
    rust_graph::check_rust_packages(
      vfs,
      rust_graph::RustGraphChecks { mod_cycles: run_topology, visibility_and_deps: run_rust },
      &mut raw_diagnostics,
    )?;
  }
  raw_diagnostics.extend(lang::check_languages_for_domains(vfs, config, domains)?);
  Ok(raw_diagnostics)
}

/// Execute file-scoped `S0` checks (`topology` and `lang`) for a single canonical `path` inside
/// `vfs` without re-scanning unrelated repository files.
///
/// # Errors
///
/// Returns `TarskiError` if `path` or its enclosing crate/proof manifests fail decoding.
pub fn check_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
) -> Result<Vec<Diagnostic>, TarskiError> {
  if !vfs.is_file(path) {
    return Ok(Vec::new());
  }
  let mut diagnostics = topology::check_topology_file(vfs, config, path)?;
  rust_graph::check_rust_package_file(vfs, path, &mut diagnostics)?;
  diagnostics.extend(lang::check_language_file(vfs, config, path)?);
  diagnostics.retain(|diagnostic| &diagnostic.file == path);
  diagnostics.sort();
  diagnostics.dedup();
  Ok(diagnostics)
}

/// Resolve all valid `<id>#<slug>` `proof-ref:` links inside `path` to their target proof Markdown
/// file and 1-based `##` theorem heading line.
///
/// # Errors
///
/// Returns `TarskiError` if `path` or a proof corpus document fails UTF-8 decoding.
pub fn resolve_proof_links_in_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
) -> Result<Vec<ProofRefLink>, TarskiError> {
  if !vfs.is_file(path) {
    return Ok(Vec::new());
  }
  rules::proof_links::resolve_proof_links_in_file(vfs, config, path)
}

/// Derive the semantic set of repository inputs inspected by `tarski_core` analyzers for `config`.
#[must_use]
pub fn watched_inputs(config: &TarskiConfig) -> WatchedInputs {
  let TarskiConfig {
    general,
    naming,
    proofs,
    project,
    portable_roots,
    topology,
    targets,
    thresholds,
    contracts,
  } = config;
  let NamingConfig { allowed_compounds: _, allowed_directories: _, banned_subwords: _, scoped } =
    naming;
  let ProjectIdentityConfig {
    banned_project_identifiers: _,
    portable_exempt_paths: _,
    ui_bundle_dir: _,
  } = project;

  let mut exact_files = collect_watched_exact_files(general, topology, thresholds, contracts);
  let markdown_dirs = collect_watched_markdown_dirs(proofs);
  let flat_dir_extensions = BTreeSet::from([(
    RepoPath::new(topology::DICTIONARIES_DIR_PREFIX.trim_end_matches('/')),
    topology::DICTIONARY_FILE_EXTENSION,
  )]);
  let (workspace_wide_trees, tree_roots, target_path_globs) =
    collect_watched_trees(topology, portable_roots, targets, scoped, &mut exact_files);

  let mut tree_extensions: Vec<&'static str> = lang::ANALYZED_SOURCE_EXTENSIONS
    .iter()
    .chain(topology::TREE_WATCHED_EXTRA_EXTENSIONS.iter())
    .copied()
    .collect();
  tree_extensions.sort_unstable();
  tree_extensions.dedup();

  let mut workspace_globs = BTreeSet::new();
  if general.use_gitignore {
    workspace_globs.insert(GITIGNORE_WATCH_GLOB.to_owned());
  }

  WatchedInputs {
    exact_files,
    markdown_dirs,
    flat_dir_extensions,
    tree_roots,
    workspace_wide_trees,
    workspace_globs,
    target_path_globs,
    tree_filenames: topology::TREE_WATCHED_FILENAMES,
    tree_extensions,
    ignored_dirs: IGNORED_WALK_DIRS,
  }
}

fn collect_watched_exact_files(
  general: &GeneralConfig,
  topology: &TopologyConfig,
  thresholds: &[ThresholdSpec],
  contracts: &[ContractSpec],
) -> BTreeSet<RepoPath> {
  let GeneralConfig {
    agents_md_hard_max_bytes: _,
    agents_md_path,
    agents_md_soft_max_bytes: _,
    banned_barrel_filenames: _,
    banned_extensions: _,
    banned_hub_stems: _,
    binary_asset_extensions: _,
    max_dir_stems: _,
    max_doc_fence_columns: _,
    max_file_bytes: _,
    max_file_lines: _,
    project_manifest_path,
    use_gitignore: _,
    waivers_path,
  } = general;
  let TopologyConfig {
    allowed_suppression_paths,
    checked_dir_roots: _,
    host_packages: _,
    peer_family_dirs: _,
    production_tsconfigs,
    s1_crate_allowed_deps: _,
    shell_entrypoints,
    zero_dep_npm_packages,
  } = topology;

  let mut exact_files = BTreeSet::new();
  exact_files.insert(RepoPath::new(DEFAULT_CONFIG_NAME));
  for &file in GOVERNED_MARKDOWN_ROOT_FILES {
    exact_files.insert(RepoPath::new(file));
  }
  for &file in topology::ROOT_PARITY_FILES {
    exact_files.insert(RepoPath::new(file));
  }
  exact_files.insert(agents_md_path.clone());
  exact_files.insert(project_manifest_path.clone());
  exact_files.insert(waivers_path.clone());
  exact_files.extend(allowed_suppression_paths.iter().cloned());
  exact_files.extend(production_tsconfigs.iter().cloned());
  exact_files.extend(shell_entrypoints.iter().cloned());
  exact_files.extend(zero_dep_npm_packages.iter().cloned());

  for ThresholdSpec { file, format: _, keys: _ } in thresholds {
    exact_files.insert(file.clone());
  }
  for ContractSpec { constants: _, manifest_constants: _, output, sources, types: _ } in contracts {
    exact_files.insert(output.clone());
    exact_files.extend(sources.iter().cloned());
  }
  exact_files
}

fn collect_watched_markdown_dirs(proofs: &ProofsConfig) -> BTreeSet<RepoPath> {
  let ProofsConfig { dir: _, prefix: _ } = proofs;
  let mut markdown_dirs = BTreeSet::new();
  for &dir in GOVERNED_MARKDOWN_DIRS {
    markdown_dirs.insert(RepoPath::new(dir));
  }
  if let Ok(proofs_dir) = RepoPath::try_new(&proofs.normalized_dir()) {
    markdown_dirs.insert(proofs_dir);
  }
  prune_covered_dirs(&mut markdown_dirs);
  markdown_dirs
}

fn collect_watched_trees(
  topology: &TopologyConfig,
  portable_roots: &[String],
  targets: &[TargetSpec],
  scoped_naming: &[ScopedNamingRule],
  exact_files: &mut BTreeSet<RepoPath>,
) -> (bool, BTreeSet<RepoPath>, BTreeSet<String>) {
  let TopologyConfig {
    allowed_suppression_paths: _,
    checked_dir_roots,
    host_packages,
    peer_family_dirs,
    production_tsconfigs: _,
    s1_crate_allowed_deps: _,
    shell_entrypoints: _,
    zero_dep_npm_packages: _,
  } = topology;

  let mut workspace_wide_trees = targets.is_empty();
  let mut tree_roots = BTreeSet::new();
  let mut target_path_globs = BTreeSet::new();

  if !workspace_wide_trees {
    tree_roots.extend(checked_dir_roots.iter().cloned());
    tree_roots.extend(host_packages.iter().cloned());
    tree_roots.extend(peer_family_dirs.iter().cloned());
    for root_pattern in portable_roots {
      classify_watch_pattern(
        root_pattern,
        &mut workspace_wide_trees,
        &mut tree_roots,
        &mut target_path_globs,
      );
    }
    for ScopedNamingRule { banned_subwords: _, exclude_paths: _, paths } in scoped_naming {
      for pattern in paths {
        classify_watch_pattern(
          pattern,
          &mut workspace_wide_trees,
          &mut tree_roots,
          &mut target_path_globs,
        );
      }
    }
    for TargetSpec {
      artifact_deps: _,
      cargo_manifest,
      cargo_package: _,
      deps: _,
      exclude_paths: _,
      id: _,
      paths,
      stratum: _,
    } in targets
    {
      if let Some(manifest) = cargo_manifest
        && let Ok(manifest_path) = RepoPath::try_new(manifest)
      {
        exact_files.insert(manifest_path);
      }
      for pattern in paths {
        classify_watch_pattern(
          pattern,
          &mut workspace_wide_trees,
          &mut tree_roots,
          &mut target_path_globs,
        );
      }
    }
  }

  if workspace_wide_trees {
    tree_roots.clear();
    target_path_globs.clear();
  } else {
    prune_covered_dirs(&mut tree_roots);
  }
  (workspace_wide_trees, tree_roots, target_path_globs)
}

fn classify_watch_pattern(
  pattern: &str,
  workspace_wide_trees: &mut bool,
  tree_roots: &mut BTreeSet<RepoPath>,
  target_path_globs: &mut BTreeSet<String>,
) {
  let norm = normalize_relative_path(pattern);
  let trimmed = norm.trim_matches('/');
  if trimmed.is_empty() || trimmed == ".*" {
    return;
  }
  if matches!(trimmed, "**" | "**/*") {
    *workspace_wide_trees = true;
  } else if let Some(prefix) = trimmed.strip_suffix("/**") {
    if let Ok(root) = RepoPath::try_new(prefix) {
      tree_roots.insert(root);
    }
  } else {
    target_path_globs.insert(trimmed.to_owned());
  }
}

fn prune_covered_dirs(dirs: &mut BTreeSet<RepoPath>) {
  let snapshot: Vec<RepoPath> = dirs.iter().cloned().collect();
  dirs.retain(|dir| {
    let dir_str = dir.as_str();
    !snapshot.iter().any(|ancestor_dir| {
      let ancestor = ancestor_dir.as_str();
      ancestor.len() < dir_str.len()
        && dir_str.starts_with(ancestor)
        && dir_str.as_bytes().get(ancestor.len()) == Some(&b'/')
    })
  });
}

#[cfg(test)]
mod testing;
#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
