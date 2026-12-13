//! Declarative `[[targets]]` acyclic DAG, stratum-edge, Cargo-sync, and portability gates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::config::{
  Diagnostic,
  LintError,
  RepoLintConfig,
  Stratum,
  TargetSpec,
  glob_matches,
  normalize_rel_path,
  read_utf8,
};
use crate::tarjan::find_cycles;

pub(super) type CargoDepTable<'a> = (String, &'a toml::map::Map<String, toml::Value>);

pub(super) fn check_target_dag_and_portability(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !cfg.targets.is_empty() {
    check_target_dag(repo_root, cfg, files, file_set, diags)?;
  }
  check_project_portability(repo_root, cfg, files, diags)?;
  Ok(())
}

pub(super) fn collect_cargo_dep_tables(
  parsed: &toml::Value,
  include_dev: bool,
) -> Vec<CargoDepTable<'_>> {
  let sections: &[&str] = if include_dev {
    &["dependencies", "dev-dependencies", "build-dependencies"]
  } else {
    &["dependencies", "build-dependencies"]
  };
  let mut out = Vec::new();
  for &sec in sections {
    if let Some(table) = parsed.get(sec).and_then(toml::Value::as_table) {
      out.push((sec.to_owned(), table));
    }
  }
  if let Some(targets) = parsed.get("target").and_then(toml::Value::as_table) {
    for (triple, target_val) in targets {
      for &sec in sections {
        if let Some(table) = target_val.get(sec).and_then(toml::Value::as_table) {
          out.push((format!("target.{triple}.{sec}"), table));
        }
      }
    }
  }
  out
}

struct TargetGraphIndex<'a> {
  manifest_rel: &'a str,
  all_targets: &'a [TargetSpec],
  id_to_idx: &'a BTreeMap<&'a str, usize>,
}

fn check_target_dag(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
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
    validate_target_paths(manifest_rel, target, files, file_set, diags);
    validate_target_edges(&graph_idx, target, &mut edges, diags);
  }

  for cycle in find_cycles(&node_ids, &edges) {
    diags.push(Diagnostic::error(
      manifest_rel,
      1,
      "target-dag-cycle",
      format!("Target-DAG cycle in `{manifest_rel}`: {}.", cycle.join(" <-> ")),
    ));
  }

  if file_set.contains("Cargo.toml") {
    verify_cargo_workspace_target_sync(repo_root, manifest_rel, &cfg.targets, diags)?;
  }
  Ok(())
}

fn validate_target_paths(
  manifest_rel: &str,
  target: &TargetSpec,
  files: &[String],
  file_set: &BTreeSet<&str>,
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
  let matched = files.iter().any(|rel| target.paths.iter().any(|pat| glob_matches(pat, rel)));
  if !matched {
    diags.push(Diagnostic::error(
      manifest_rel,
      1,
      "target-dag-paths",
      format!("Target '{}' `paths` matched zero repository files.", target.id),
    ));
  }
  if let Some(cargo_rel) = &target.cargo_manifest {
    let norm = normalize_rel_path(cargo_rel);
    if !file_set.contains(norm.as_str()) {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-paths",
        format!("Target '{}' `cargo_manifest` '{norm}' does not exist.", target.id),
      ));
    }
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
  for dep_id in &target.deps {
    let Some(&dep_idx) = graph.id_to_idx.get(dep_id.as_str()) else {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-ref",
        format!("Target '{}' references unknown `deps` target '{dep_id}'.", target.id),
      ));
      continue;
    };
    if dep_id == &target.id {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-cycle",
        format!("Target '{}' cannot list itself in `deps`.", target.id),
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
          "Stratum {:?} target '{}' cannot depend on {:?} target '{dep_id}' via `deps`.",
          target.stratum, target.id, dep_stratum
        ),
      ));
    }
  }

  for tool_id in &target.tool_deps {
    let Some(&tool_idx) = graph.id_to_idx.get(tool_id.as_str()) else {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-ref",
        format!("Target '{}' references unknown `tool_deps` target '{tool_id}'.", target.id),
      ));
      continue;
    };
    if tool_id == &target.id {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-cycle",
        format!("Target '{}' cannot list itself in `tool_deps`.", target.id),
      ));
      continue;
    }
    out_set.insert(tool_id.clone());
    let tool_stratum = graph.all_targets[tool_idx].stratum;
    if tool_stratum != Stratum::S0 {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-stratum",
        format!(
          "Target '{}' `tool_deps` entry '{tool_id}' must belong to Stratum S0 (found {:?}).",
          target.id, tool_stratum
        ),
      ));
    }
  }
}

fn verify_cargo_workspace_target_sync(
  repo_root: &Path,
  manifest_rel: &str,
  targets: &[TargetSpec],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw_root = read_utf8(&repo_root.join("Cargo.toml"))?;
  let parsed_root: toml::Value = toml::from_str(&raw_root)
    .map_err(|err| LintError::Parse { path: "Cargo.toml".to_owned(), message: err.to_string() })?;
  let Some(members) =
    parsed_root.get("workspace").and_then(|w| w.get("members")).and_then(toml::Value::as_array)
  else {
    return Ok(());
  };

  let s1_by_pkg: BTreeMap<&str, &TargetSpec> = targets
    .iter()
    .filter(|t| t.stratum == Stratum::S1)
    .filter_map(|t| t.cargo_package.as_deref().map(|pkg| (pkg, t)))
    .collect();

  for member in members.iter().filter_map(toml::Value::as_str) {
    let crate_manifest = format!("{}/Cargo.toml", normalize_rel_path(member));
    let full = repo_root.join(&crate_manifest);
    if !full.is_file() {
      continue;
    }
    let parsed_crate: toml::Value = toml::from_str(&read_utf8(&full)?)
      .map_err(|err| LintError::Parse { path: crate_manifest.clone(), message: err.to_string() })?;
    let Some(pkg_name) =
      parsed_crate.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
    else {
      continue;
    };
    let Some(owner_target) = s1_by_pkg.get(pkg_name) else {
      diags.push(Diagnostic::error(
        manifest_rel,
        1,
        "target-dag-cargo-sync",
        format!(
          "Workspace member '{pkg_name}' (`{crate_manifest}`) has no matching S1 `[[targets]]` entry."
        ),
      ));
      continue;
    };
    let declared_deps: BTreeSet<&str> = owner_target.deps.iter().map(String::as_str).collect();
    for (_sec, table) in collect_cargo_dep_tables(&parsed_crate, false) {
      for dep_pkg in table.keys() {
        if let Some(dep_target) = s1_by_pkg.get(dep_pkg.as_str())
          && !declared_deps.contains(dep_target.id.as_str())
        {
          diags.push(Diagnostic::error(
            manifest_rel,
            1,
            "target-dag-cargo-sync",
            format!(
              "Target '{}' (`{pkg_name}`) is missing `deps` edge '{}' required by `{crate_manifest}`.",
              owner_target.id, dep_target.id
            ),
          ));
        }
      }
    }
  }
  Ok(())
}

fn check_project_portability(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let banned: Vec<(&str, String)> = cfg
    .project
    .banned_project_identifiers
    .iter()
    .filter(|ident| !ident.is_empty())
    .map(|ident| (ident.as_str(), ident.to_ascii_lowercase()))
    .collect();
  if banned.is_empty() || cfg.portable_roots.is_empty() {
    return Ok(());
  }

  let manifest_rel = &cfg.general.project_manifest_path;
  for rel in files {
    if !cfg.portable_roots.iter().any(|pat| glob_matches(pat, rel))
      || cfg.project.portable_exempt_paths.iter().any(|pat| glob_matches(pat, rel))
    {
      continue;
    }
    let rel_lower = rel.to_ascii_lowercase();
    if let Some((orig, _)) = banned.iter().find(|(_, needle)| rel_lower.contains(needle)) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "project-portability",
        format!(
          "Portable framework path '{rel}' contains banned project identifier '{orig}'; move domain files or exempt in `{manifest_rel}`."
        ),
      ));
      continue;
    }

    let full = repo_root.join(rel);
    let bytes = fs::read(&full).map_err(|source| LintError::Io { path: full, source })?;
    let Ok(content) = std::str::from_utf8(&bytes) else {
      continue;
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
  Ok(())
}

#[cfg(test)]
#[path = "target_dag_test.rs"]
mod tests;
