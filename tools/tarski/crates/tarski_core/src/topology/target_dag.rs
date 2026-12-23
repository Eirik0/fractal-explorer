//! Declarative `[[targets]]` acyclic DAG, stratum-edge, Cargo/Python sync, and portability gates.

use std::collections::{BTreeMap, BTreeSet};

use super::strata_and_deps::python::{build_python_module_index, resolve_python_file_imports};
use crate::config::{
  Stratum,
  TargetSpec,
  TarskiConfig,
  glob_matches,
  resolve_posix_join,
  target_matches_path,
};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError, canonical_relative_cow};
use crate::tarjan::find_cycles;
use crate::toml_scan::collect_cargo_dep_tables;
use crate::vfs::RepoVfs;

pub(super) fn check_target_dag_and_portability(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if !config.targets.is_empty() {
    check_target_dag(vfs, config, diagnostics)?;
  }
  check_project_portability(vfs, config, diagnostics);
  Ok(())
}

pub(super) fn check_target_dag_and_portability_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if !config.targets.is_empty() {
    if path == &config.general.project_manifest_path {
      check_target_dag(vfs, config, diagnostics)?;
    } else {
      validate_total_target_file_coverage(
        &config.general.project_manifest_path,
        &config.targets,
        std::slice::from_ref(path),
        diagnostics,
      );
      if path.has_extension("py") {
        let py_files: Vec<&RepoPath> =
          vfs.files().iter().filter(|p| p.has_extension("py")).collect();
        let module_to_file = build_python_module_index(&py_files);
        verify_single_python_file_imports(
          vfs,
          &config.targets,
          path,
          &module_to_file,
          diagnostics,
        )?;
      }
    }
  }
  check_single_file_portability(vfs, config, path, diagnostics);
  Ok(())
}

pub(super) fn file_contains_banned_project_identifier(
  vfs: &RepoVfs,
  path: &RepoPath,
  banned_lower: &[String],
) -> bool {
  let path_lower = path.as_str().to_ascii_lowercase();
  if banned_lower.iter().any(|needle| path_lower.contains(needle)) {
    return true;
  }
  let Some(bytes) = vfs.read_bytes(path) else {
    return false;
  };
  let Ok(content) = std::str::from_utf8(bytes) else {
    return false;
  };
  content.lines().any(|line| {
    let line_lower = line.to_ascii_lowercase();
    banned_lower.iter().any(|needle| line_lower.contains(needle))
  })
}

struct TargetGraphIndex<'a> {
  manifest_path: &'a RepoPath,
  all_targets: &'a [TargetSpec],
  id_to_index: &'a BTreeMap<&'a str, usize>,
}

fn check_target_dag(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let files = vfs.files();
  let manifest_path = &config.general.project_manifest_path;
  let mut id_to_index: BTreeMap<&str, usize> = BTreeMap::new();
  for (i, target) in config.targets.iter().enumerate() {
    if id_to_index.insert(target.id.as_str(), i).is_some() {
      diagnostics.push(Diagnostic::error(
        manifest_path,
        1,
        "target-dag-ref",
        format!("Duplicate `[[targets]]` id '{}' in `{manifest_path}`.", target.id),
      ));
    }
  }

  let graph_index =
    TargetGraphIndex { manifest_path, all_targets: &config.targets, id_to_index: &id_to_index };
  let mut node_ids: Vec<String> = Vec::with_capacity(config.targets.len());
  let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  for target in &config.targets {
    node_ids.push(target.id.clone());
    validate_target_paths(vfs, manifest_path, target, files, diagnostics);
    validate_target_edges(&graph_index, target, &mut edges, diagnostics);
  }
  validate_total_target_file_coverage(manifest_path, &config.targets, files, diagnostics);

  for cycle in find_cycles(&node_ids, &edges) {
    diagnostics.push(Diagnostic::error(
      manifest_path,
      1,
      "target-dag-cycle",
      format!("Target-DAG cycle in `{manifest_path}`: {}.", cycle.join(" <-> ")),
    ));
  }

  verify_cargo_target_sync(vfs, manifest_path, &config.targets, diagnostics)?;
  verify_python_target_imports(vfs, &config.targets, diagnostics)?;
  Ok(())
}

fn validate_target_paths(
  vfs: &RepoVfs,
  manifest_path: &RepoPath,
  target: &TargetSpec,
  files: &[RepoPath],
  diagnostics: &mut Vec<Diagnostic>,
) {
  if target.paths.is_empty() {
    diagnostics.push(Diagnostic::error(
      manifest_path,
      1,
      "target-dag-paths",
      format!("Target '{}' must declare at least one `paths` glob.", target.id),
    ));
    return;
  }
  let matched = files.iter().any(|path| target_matches_path(target, path.as_str()));
  if !matched {
    diagnostics.push(Diagnostic::error(
      manifest_path,
      1,
      "target-dag-paths",
      format!("Target '{}' `paths` matched zero repository files.", target.id),
    ));
  }
  if let Some(cargo_path) = &target.cargo_manifest
    && vfs.find_file(cargo_path).is_none()
  {
    let norm = canonical_relative_cow(cargo_path);
    diagnostics.push(Diagnostic::error(
      manifest_path,
      1,
      "target-dag-paths",
      format!("Target '{}' `cargo_manifest` '{norm}' does not exist.", target.id),
    ));
  }
}

fn validate_target_edges(
  graph: &TargetGraphIndex<'_>,
  target: &TargetSpec,
  edges: &mut BTreeMap<String, BTreeSet<String>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let manifest_path = graph.manifest_path;
  let out_set = edges.entry(target.id.clone()).or_default();
  for (edge_label, dep_list) in [("deps", &target.deps), ("artifact_deps", &target.artifact_deps)] {
    for dep_id in dep_list {
      let Some(&dep_index) = graph.id_to_index.get(dep_id.as_str()) else {
        diagnostics.push(Diagnostic::error(
          manifest_path,
          1,
          "target-dag-ref",
          format!("Target '{}' references unknown `{edge_label}` target '{dep_id}'.", target.id),
        ));
        continue;
      };
      if dep_id == &target.id {
        diagnostics.push(Diagnostic::error(
          manifest_path,
          1,
          "target-dag-cycle",
          format!("Target '{}' cannot list itself in `{edge_label}`.", target.id),
        ));
        continue;
      }
      out_set.insert(dep_id.clone());
      let dep_stratum = graph.all_targets[dep_index].stratum;
      if (target.stratum == Stratum::S0 && dep_stratum != Stratum::S0)
        || (target.stratum == Stratum::S1 && dep_stratum != Stratum::S1)
      {
        diagnostics.push(Diagnostic::error(
          manifest_path,
          1,
          "target-dag-stratum",
          format!(
            "Stratum {:?} target '{}' cannot depend on {:?} target '{dep_id}' via `{edge_label}`.",
            target.stratum, target.id, dep_stratum
          ),
        ));
      }
    }
  }
}

fn validate_total_target_file_coverage(
  manifest_path: &RepoPath,
  targets: &[TargetSpec],
  files: &[RepoPath],
  diagnostics: &mut Vec<Diagnostic>,
) {
  for file_path in files {
    let is_owned = targets.iter().any(|target| target_matches_path(target, file_path.as_str()));
    if !is_owned {
      diagnostics.push(Diagnostic::error(
        file_path,
        1,
        "target-dag-unowned",
        format!(
          "File '{file_path}' does not match any `[[targets]]` entry in `{manifest_path}`; every tracked file must belong to at least one target."
        ),
      ));
    }
  }
}

struct CargoTargetIndex<'a> {
  manifest_path: &'a RepoPath,
  by_package: BTreeMap<&'a str, &'a TargetSpec>,
  by_manifest: BTreeMap<RepoPath, &'a TargetSpec>,
}

fn verify_cargo_target_sync(
  vfs: &RepoVfs,
  manifest_path: &RepoPath,
  targets: &[TargetSpec],
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let mut by_package: BTreeMap<&str, &TargetSpec> = BTreeMap::new();
  let mut by_manifest: BTreeMap<RepoPath, &TargetSpec> = BTreeMap::new();
  let mut manifests_to_check: BTreeSet<RepoPath> =
    vfs.files().iter().filter(|path| path.as_str().ends_with("/Cargo.toml")).cloned().collect();
  for target in targets {
    if let Some(package) = target.cargo_package.as_deref() {
      by_package.insert(package, target);
    }
    if let Some(cargo_manifest_path) = target.cargo_manifest.as_deref() {
      if let Some(found) = vfs.find_file(cargo_manifest_path) {
        by_manifest.insert(found.clone(), target);
        manifests_to_check.insert(found.clone());
      } else if let Ok(key) = RepoPath::try_new(cargo_manifest_path) {
        by_manifest.insert(key, target);
      }
    }
  }

  let index = CargoTargetIndex { manifest_path, by_package, by_manifest };
  for crate_manifest in &manifests_to_check {
    let parsed_crate: toml::Value =
      toml::from_str(vfs.read_utf8(crate_manifest)?).map_err(|error| TarskiError::Parse {
        path: crate_manifest.clone(),
        message: error.to_string(),
      })?;
    let Some(package_name) =
      parsed_crate.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
    else {
      continue;
    };
    let owner_option =
      index.by_manifest.get(crate_manifest).or_else(|| index.by_package.get(package_name)).copied();
    let Some(owner_target) = owner_option.filter(|target| {
      target
        .cargo_manifest
        .as_deref()
        .is_some_and(|declared| canonical_relative_cow(declared) == crate_manifest.as_str())
        && target_matches_path(target, crate_manifest.as_str())
    }) else {
      diagnostics.push(Diagnostic::error(
        manifest_path,
        1,
        "target-dag-cargo-sync",
        format!(
          "Cargo crate '{package_name}' (`{crate_manifest}`) must bind `cargo_manifest` and `paths` on its owning `[[targets]]` entry."
        ),
      ));
      continue;
    };
    verify_single_cargo_manifest_deps(
      &index,
      (crate_manifest, package_name),
      &parsed_crate,
      owner_target,
      diagnostics,
    );
  }
  Ok(())
}

fn verify_single_cargo_manifest_deps(
  index: &CargoTargetIndex<'_>,
  crate_info: (&RepoPath, &str),
  parsed_crate: &toml::Value,
  owner_target: &TargetSpec,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (crate_manifest, package_name) = crate_info;
  let declared_deps: BTreeSet<&str> = owner_target.deps.iter().map(String::as_str).collect();
  let parent_dir = crate_manifest.parent_dir();
  let mut missing_targets: BTreeSet<&str> = BTreeSet::new();

  for (_section, table) in collect_cargo_dep_tables(parsed_crate, true) {
    for (dep_key, dep_value) in table {
      let actual_package =
        dep_value.get("package").and_then(toml::Value::as_str).unwrap_or(dep_key.as_str());
      let resolved_target = dep_value.get("path").and_then(toml::Value::as_str).map_or_else(
        || index.by_package.get(actual_package).copied(),
        |relative_path| {
          let dep_manifest =
            format!("{}/Cargo.toml", resolve_posix_join(parent_dir, relative_path));
          index
            .by_manifest
            .get(dep_manifest.as_str())
            .or_else(|| index.by_package.get(actual_package))
            .copied()
        },
      );
      if let Some(dep_target) = resolved_target
        && dep_target.id != owner_target.id
        && !declared_deps.contains(dep_target.id.as_str())
      {
        missing_targets.insert(dep_target.id.as_str());
      }
    }
  }
  for missing_id in missing_targets {
    diagnostics.push(Diagnostic::error(
      index.manifest_path,
      1,
      "target-dag-cargo-sync",
      format!(
        "Target '{}' (`{package_name}`) is missing `deps` edge '{missing_id}' required by `{crate_manifest}`.",
        owner_target.id
      ),
    ));
  }
}

fn verify_python_target_imports(
  vfs: &RepoVfs,
  targets: &[TargetSpec],
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let py_files: Vec<&RepoPath> =
    vfs.files().iter().filter(|path| path.has_extension("py")).collect();
  if py_files.is_empty() {
    return Ok(());
  }
  let module_to_file = build_python_module_index(&py_files);
  for path in py_files {
    verify_single_python_file_imports(vfs, targets, path, &module_to_file, diagnostics)?;
  }
  Ok(())
}

fn verify_single_python_file_imports(
  vfs: &RepoVfs,
  targets: &[TargetSpec],
  path: &RepoPath,
  module_to_file: &BTreeMap<String, &RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let Some(owner_target) = targets.iter().find(|target| target_matches_path(target, path.as_str()))
  else {
    return Ok(());
  };
  let declared_deps: BTreeSet<&str> = owner_target.deps.iter().map(String::as_str).collect();
  let source = vfs.read_utf8(path)?;
  let mut reported: BTreeSet<String> = BTreeSet::new();
  for resolved in resolve_python_file_imports(path.as_str(), source, module_to_file) {
    let Some(to_target) =
      targets.iter().find(|target| target_matches_path(target, resolved.target_path.as_str()))
    else {
      continue;
    };
    if to_target.id != owner_target.id
      && !declared_deps.contains(to_target.id.as_str())
      && reported.insert(to_target.id.clone())
    {
      diagnostics.push(
        Diagnostic::error(
          path,
          resolved.line,
          "target-dag-python-sync",
          format!(
            "Target '{}' module '{path}' imports '{}' (target '{}') without declaring '{}' in `[[targets]].deps`.",
            owner_target.id, resolved.target_path, to_target.id, to_target.id
          ),
        )
        .with_span(resolved.span),
      );
    }
  }
  Ok(())
}

fn check_project_portability(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if config.project.banned_project_identifiers.iter().all(String::is_empty)
    || config.portable_roots.is_empty()
  {
    return;
  }
  for path in vfs.files() {
    check_single_file_portability(vfs, config, path, diagnostics);
  }
}

fn check_single_file_portability(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if config.portable_roots.is_empty()
    || !config.portable_roots.iter().any(|pattern| glob_matches(pattern, path.as_str()))
    || config
      .project
      .portable_exempt_paths
      .iter()
      .any(|pattern| glob_matches(pattern, path.as_str()))
  {
    return;
  }
  let banned: Vec<(&str, String)> = config
    .project
    .banned_project_identifiers
    .iter()
    .filter(|identifier| !identifier.is_empty())
    .map(|identifier| (identifier.as_str(), identifier.to_ascii_lowercase()))
    .collect();
  if banned.is_empty() {
    return;
  }
  let manifest_path = &config.general.project_manifest_path;
  let path_lower = path.as_str().to_ascii_lowercase();
  if let Some((original, _)) = banned.iter().find(|(_, needle)| path_lower.contains(needle)) {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "project-portability",
      format!(
        "Portable framework path '{path}' contains banned project identifier '{original}'; move domain files or exempt in `{manifest_path}`."
      ),
    ));
    return;
  }
  let Some(bytes) = vfs.read_bytes(path) else {
    return;
  };
  let Ok(content) = std::str::from_utf8(bytes) else {
    return;
  };
  for (i, line) in content.lines().enumerate() {
    let line_lower = line.to_ascii_lowercase();
    if let Some((original, _)) = banned.iter().find(|(_, needle)| line_lower.contains(needle)) {
      diagnostics.push(Diagnostic::error(
        path,
        i + 1,
        "project-portability",
        format!(
          "Hardcoded project identifier '{original}' is forbidden in portable framework file '{path}'; move metadata to `{manifest_path}`."
        ),
      ));
    }
  }
}

#[cfg(test)]
#[path = "target_dag_test.rs"]
mod tests;
