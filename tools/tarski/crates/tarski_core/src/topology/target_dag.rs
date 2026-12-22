//! Declarative `[[targets]]` acyclic DAG, stratum-edge, Cargo/Python sync, and portability gates.

use std::collections::{BTreeMap, BTreeSet};

use super::python_strata::{build_python_module_index, resolve_python_file_imports};
use crate::config::{
  Stratum,
  TargetSpec,
  TarskiConfig,
  glob_matches,
  has_ext,
  resolve_posix_join,
  target_matches_path,
};
use crate::diagnostics::{Diagnostic, LintError, RepoPath, canonical_rel_cow};
use crate::tarjan::find_cycles;
use crate::toml_scan::collect_cargo_dep_tables;
use crate::vfs::RepoVfs;

pub(super) fn check_target_dag_and_portability(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !cfg.targets.is_empty() {
    check_target_dag(vfs, cfg, diags)?;
  }
  check_project_portability(vfs, cfg, diags);
  Ok(())
}

pub(super) fn check_target_dag_and_portability_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !cfg.targets.is_empty() {
    if rel == &cfg.general.project_manifest_path {
      check_target_dag(vfs, cfg, diags)?;
    } else {
      validate_total_target_file_coverage(
        &cfg.general.project_manifest_path,
        &cfg.targets,
        std::slice::from_ref(rel),
        diags,
      );
      if has_ext(rel.as_str(), "py") {
        let py_files: Vec<&RepoPath> =
          vfs.files().iter().filter(|p| has_ext(p.as_str(), "py")).collect();
        let module_to_file = build_python_module_index(&py_files);
        verify_single_python_file_imports(vfs, &cfg.targets, rel, &module_to_file, diags)?;
      }
    }
  }
  check_single_file_portability(vfs, cfg, rel, diags);
  Ok(())
}

pub(super) fn file_contains_banned_project_identifier(
  vfs: &RepoVfs,
  rel: &RepoPath,
  banned_lower: &[String],
) -> bool {
  let rel_lower = rel.as_str().to_ascii_lowercase();
  if banned_lower.iter().any(|needle| rel_lower.contains(needle)) {
    return true;
  }
  let Some(bytes) = vfs.read_bytes(rel) else {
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
  manifest_rel: &'a RepoPath,
  all_targets: &'a [TargetSpec],
  id_to_idx: &'a BTreeMap<&'a str, usize>,
}

fn check_target_dag(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let files = vfs.files();
  let manifest_rel = &cfg.general.project_manifest_path;
  let mut id_to_idx: BTreeMap<&str, usize> = BTreeMap::new();
  for (idx, target) in cfg.targets.iter().enumerate() {
    if id_to_idx.insert(target.id.as_str(), idx).is_some() {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-ref",
        format!("Duplicate `[[targets]]` id '{}' in `{manifest_rel}`.", target.id),
      ));
    }
  }

  let graph_idx =
    TargetGraphIndex { manifest_rel, all_targets: &cfg.targets, id_to_idx: &id_to_idx };
  let mut node_ids: Vec<String> = Vec::with_capacity(cfg.targets.len());
  let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  for target in &cfg.targets {
    node_ids.push(target.id.clone());
    validate_target_paths(vfs, manifest_rel, target, files, diags);
    validate_target_edges(&graph_idx, target, &mut edges, diags);
  }
  validate_total_target_file_coverage(manifest_rel, &cfg.targets, files, diags);

  for cycle in find_cycles(&node_ids, &edges) {
    diags.push(Diagnostic::error(
      manifest_rel,
      1,
      "target-dag-cycle",
      format!("Target-DAG cycle in `{manifest_rel}`: {}.", cycle.join(" <-> ")),
    ));
  }

  verify_cargo_target_sync(vfs, manifest_rel, &cfg.targets, diags)?;
  verify_python_target_imports(vfs, &cfg.targets, diags)?;
  Ok(())
}

fn validate_target_paths(
  vfs: &RepoVfs,
  manifest_rel: &RepoPath,
  target: &TargetSpec,
  files: &[RepoPath],
  diags: &mut Vec<Diagnostic>,
) {
  if target.paths.is_empty() {
    diags.push(Diagnostic::error(
      manifest_rel,
      1,
      "target-dag-paths",
      format!("Target '{}' must declare at least one `paths` glob.", target.id),
    ));
    return;
  }
  let matched = files.iter().any(|rel| target_matches_path(target, rel.as_str()));
  if !matched {
    diags.push(Diagnostic::error(
      manifest_rel,
      1,
      "target-dag-paths",
      format!("Target '{}' `paths` matched zero repository files.", target.id),
    ));
  }
  if let Some(cargo_rel) = &target.cargo_manifest
    && vfs.find_file(cargo_rel).is_none()
  {
    let norm = canonical_rel_cow(cargo_rel);
    diags.push(Diagnostic::error(
      manifest_rel,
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
  diags: &mut Vec<Diagnostic>,
) {
  let manifest_rel = graph.manifest_rel;
  let out_set = edges.entry(target.id.clone()).or_default();
  for (edge_label, dep_list) in [("deps", &target.deps), ("artifact_deps", &target.artifact_deps)] {
    for dep_id in dep_list {
      let Some(&dep_idx) = graph.id_to_idx.get(dep_id.as_str()) else {
        diags.push(Diagnostic::error(
          manifest_rel,
          1,
          "target-dag-ref",
          format!("Target '{}' references unknown `{edge_label}` target '{dep_id}'.", target.id),
        ));
        continue;
      };
      if dep_id == &target.id {
        diags.push(Diagnostic::error(
          manifest_rel,
          1,
          "target-dag-cycle",
          format!("Target '{}' cannot list itself in `{edge_label}`.", target.id),
        ));
        continue;
      }
      out_set.insert(dep_id.clone());
      let dep_stratum = graph.all_targets[dep_idx].stratum;
      if (target.stratum == Stratum::S0 && dep_stratum != Stratum::S0)
        || (target.stratum == Stratum::S1 && dep_stratum != Stratum::S1)
      {
        diags.push(Diagnostic::error(
          manifest_rel,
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
  manifest_rel: &RepoPath,
  targets: &[TargetSpec],
  files: &[RepoPath],
  diags: &mut Vec<Diagnostic>,
) {
  for rel in files {
    let is_owned = targets.iter().any(|target| target_matches_path(target, rel.as_str()));
    if !is_owned {
      diags.push(Diagnostic::error(
        rel,
        1,
        "target-dag-unowned",
        format!(
          "File '{rel}' does not match any `[[targets]]` entry in `{manifest_rel}`; every tracked file must belong to at least one target."
        ),
      ));
    }
  }
}

struct CargoTargetIndex<'a> {
  manifest_rel: &'a RepoPath,
  by_pkg: BTreeMap<&'a str, &'a TargetSpec>,
  by_manifest: BTreeMap<RepoPath, &'a TargetSpec>,
}

fn verify_cargo_target_sync(
  vfs: &RepoVfs,
  manifest_rel: &RepoPath,
  targets: &[TargetSpec],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let mut by_pkg: BTreeMap<&str, &TargetSpec> = BTreeMap::new();
  let mut by_manifest: BTreeMap<RepoPath, &TargetSpec> = BTreeMap::new();
  let mut manifests_to_check: BTreeSet<RepoPath> =
    vfs.files().iter().filter(|rel| rel.as_str().ends_with("/Cargo.toml")).cloned().collect();
  for target in targets {
    if let Some(pkg) = target.cargo_package.as_deref() {
      by_pkg.insert(pkg, target);
    }
    if let Some(manifest_path) = target.cargo_manifest.as_deref() {
      if let Some(found) = vfs.find_file(manifest_path) {
        by_manifest.insert(found.clone(), target);
        manifests_to_check.insert(found.clone());
      } else if let Ok(key) = RepoPath::try_new(manifest_path) {
        by_manifest.insert(key, target);
      }
    }
  }

  let index = CargoTargetIndex { manifest_rel, by_pkg, by_manifest };
  for crate_manifest in &manifests_to_check {
    let parsed_crate: toml::Value = toml::from_str(vfs.read_utf8(crate_manifest)?)
      .map_err(|err| LintError::Parse { path: crate_manifest.clone(), message: err.to_string() })?;
    let Some(pkg_name) =
      parsed_crate.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
    else {
      continue;
    };
    let owner_opt =
      index.by_manifest.get(crate_manifest).or_else(|| index.by_pkg.get(pkg_name)).copied();
    let Some(owner_target) = owner_opt.filter(|target| {
      target
        .cargo_manifest
        .as_deref()
        .is_some_and(|declared| canonical_rel_cow(declared) == crate_manifest.as_str())
        && target_matches_path(target, crate_manifest.as_str())
    }) else {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-cargo-sync",
        format!(
          "Cargo crate '{pkg_name}' (`{crate_manifest}`) must bind `cargo_manifest` and `paths` on its owning `[[targets]]` entry."
        ),
      ));
      continue;
    };
    verify_single_cargo_manifest_deps(
      &index,
      (crate_manifest, pkg_name),
      &parsed_crate,
      owner_target,
      diags,
    );
  }
  Ok(())
}

fn verify_single_cargo_manifest_deps(
  index: &CargoTargetIndex<'_>,
  crate_info: (&RepoPath, &str),
  parsed_crate: &toml::Value,
  owner_target: &TargetSpec,
  diags: &mut Vec<Diagnostic>,
) {
  let (crate_manifest, pkg_name) = crate_info;
  let declared_deps: BTreeSet<&str> = owner_target.deps.iter().map(String::as_str).collect();
  let parent_dir = crate_manifest.parent_dir();
  let mut missing_targets: BTreeSet<&str> = BTreeSet::new();

  for (_sec, table) in collect_cargo_dep_tables(parsed_crate, true) {
    for (dep_key, dep_val) in table {
      let actual_pkg =
        dep_val.get("package").and_then(toml::Value::as_str).unwrap_or(dep_key.as_str());
      let resolved_target = dep_val.get("path").and_then(toml::Value::as_str).map_or_else(
        || index.by_pkg.get(actual_pkg).copied(),
        |rel_path| {
          let dep_manifest = format!("{}/Cargo.toml", resolve_posix_join(parent_dir, rel_path));
          index
            .by_manifest
            .get(dep_manifest.as_str())
            .or_else(|| index.by_pkg.get(actual_pkg))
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
    diags.push(Diagnostic::error(
      index.manifest_rel,
      1,
      "target-dag-cargo-sync",
      format!(
        "Target '{}' (`{pkg_name}`) is missing `deps` edge '{missing_id}' required by `{crate_manifest}`.",
        owner_target.id
      ),
    ));
  }
}

fn verify_python_target_imports(
  vfs: &RepoVfs,
  targets: &[TargetSpec],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let py_files: Vec<&RepoPath> =
    vfs.files().iter().filter(|rel| has_ext(rel.as_str(), "py")).collect();
  if py_files.is_empty() {
    return Ok(());
  }
  let module_to_file = build_python_module_index(&py_files);
  for rel in py_files {
    verify_single_python_file_imports(vfs, targets, rel, &module_to_file, diags)?;
  }
  Ok(())
}

fn verify_single_python_file_imports(
  vfs: &RepoVfs,
  targets: &[TargetSpec],
  rel: &RepoPath,
  module_to_file: &BTreeMap<String, &str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(owner_target) = targets.iter().find(|target| target_matches_path(target, rel.as_str()))
  else {
    return Ok(());
  };
  let declared_deps: BTreeSet<&str> = owner_target.deps.iter().map(String::as_str).collect();
  let src = vfs.read_utf8(rel)?;
  let mut reported: BTreeSet<String> = BTreeSet::new();
  for resolved in resolve_python_file_imports(rel.as_str(), src, module_to_file) {
    let Some(to_target) =
      targets.iter().find(|target| target_matches_path(target, resolved.target_rel))
    else {
      continue;
    };
    if to_target.id != owner_target.id
      && !declared_deps.contains(to_target.id.as_str())
      && reported.insert(to_target.id.clone())
    {
      diags.push(
        Diagnostic::error(
          rel,
          resolved.line,
          "target-dag-python-sync",
          format!(
            "Target '{}' module '{rel}' imports '{}' (target '{}') without declaring '{}' in `[[targets]].deps`.",
            owner_target.id, resolved.target_rel, to_target.id, to_target.id
          ),
        )
        .with_span(resolved.span),
      );
    }
  }
  Ok(())
}

fn check_project_portability(vfs: &RepoVfs, cfg: &TarskiConfig, diags: &mut Vec<Diagnostic>) {
  if cfg.project.banned_project_identifiers.iter().all(String::is_empty)
    || cfg.portable_roots.is_empty()
  {
    return;
  }
  for rel in vfs.files() {
    check_single_file_portability(vfs, cfg, rel, diags);
  }
}

fn check_single_file_portability(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) {
  if cfg.portable_roots.is_empty()
    || !cfg.portable_roots.iter().any(|pat| glob_matches(pat, rel.as_str()))
    || cfg.project.portable_exempt_paths.iter().any(|pat| glob_matches(pat, rel.as_str()))
  {
    return;
  }
  let banned: Vec<(&str, String)> = cfg
    .project
    .banned_project_identifiers
    .iter()
    .filter(|ident| !ident.is_empty())
    .map(|ident| (ident.as_str(), ident.to_ascii_lowercase()))
    .collect();
  if banned.is_empty() {
    return;
  }
  let manifest_rel = &cfg.general.project_manifest_path;
  let rel_lower = rel.as_str().to_ascii_lowercase();
  if let Some((orig, _)) = banned.iter().find(|(_, needle)| rel_lower.contains(needle)) {
    diags.push(Diagnostic::error(
      rel,
      1,
      "project-portability",
      format!(
        "Portable framework path '{rel}' contains banned project identifier '{orig}'; move domain files or exempt in `{manifest_rel}`."
      ),
    ));
    return;
  }
  let Some(bytes) = vfs.read_bytes(rel) else {
    return;
  };
  let Ok(content) = std::str::from_utf8(bytes) else {
    return;
  };
  for (idx, line) in content.lines().enumerate() {
    let line_lower = line.to_ascii_lowercase();
    if let Some((orig, _)) = banned.iter().find(|(_, needle)| line_lower.contains(needle)) {
      diags.push(Diagnostic::error(
        rel,
        idx + 1,
        "project-portability",
        format!(
          "Hardcoded project identifier '{orig}' is forbidden in portable framework file '{rel}'; move metadata to `{manifest_rel}`."
        ),
      ));
    }
  }
}

#[cfg(test)]
#[path = "target_dag_test.rs"]
mod tests;
