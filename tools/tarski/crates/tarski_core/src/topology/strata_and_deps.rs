//! Cross-stratum import isolation (`stratum-isolation`), Stratum `S1` Cargo/npm dependency bounds
//! (`s1-dependency-bound`), and repository-wide static import-pair extraction.

pub(super) mod python;

use std::collections::{BTreeMap, BTreeSet};

use oxc_allocator::Allocator;
use oxc_ast::ast::ModuleDeclaration;
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;

use self::python::{PythonStratumIndex, RULE_STRATUM_ISOLATION};
use crate::config::{Stratum, TargetSpec, TarskiConfig, classify_stratum, resolve_posix_join};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError, normalize_relative_path};
use crate::tarjan::insert_undirected_pair;
use crate::toml_scan::collect_cargo_dep_tables;
use crate::vfs::RepoVfs;

#[must_use]
pub fn collect_static_import_pairs(vfs: &RepoVfs) -> BTreeSet<(RepoPath, RepoPath)> {
  let mut pairs = BTreeSet::new();
  for path in vfs.files() {
    if path.has_extension("ts")
      && let Ok(source) = vfs.read_utf8(path)
    {
      for spec in extract_ts_import_specifiers(path.as_str(), source) {
        if let Some(target) = resolve_ts_import_target(vfs, path, &spec) {
          insert_undirected_pair(&mut pairs, path, &target);
        }
      }
    }
  }
  crate::rust_graph::collect_rust_mod_import_pairs(vfs, &mut pairs);
  python::collect_python_import_pairs(vfs, &mut pairs);
  pairs
}

pub(super) fn check_stratum_import_isolation(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if config.targets.is_empty() {
    return Ok(());
  }
  let files = vfs.files();
  let py_index = PythonStratumIndex::new(files, &config.targets);
  for file_path in files {
    check_stratum_import_entry(vfs, config, Some(&py_index), file_path, diagnostics)?;
  }
  Ok(())
}

pub(super) fn check_single_stratum_import_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if config.targets.is_empty()
    || !(path.as_str() == "Cargo.toml"
      || path.as_str().ends_with("/Cargo.toml")
      || path.has_extension("ts")
      || path.has_extension("py"))
  {
    return Ok(());
  }
  if path.has_extension("py") {
    let py_index = PythonStratumIndex::new(vfs.files(), &config.targets);
    check_stratum_import_entry(vfs, config, Some(&py_index), path, diagnostics)
  } else {
    check_stratum_import_entry(vfs, config, None, path, diagnostics)
  }
}

pub(super) fn check_s1_dependency_bounds(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  focus_file: Option<&RepoPath>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if let Some(focused) = focus_file {
    return check_s1_dependency_bounds_file(vfs, config, focused, diagnostics);
  }
  let s1_by_package = collect_s1_targets_by_package(&config.targets);
  check_project_s1_allowed_deps_config(config, &s1_by_package, diagnostics);
  let allowed_workspace_union = collect_allowed_workspace_union(config, &s1_by_package);
  let internal_by_package = collect_internal_s1_deps_by_package(&config.targets, &s1_by_package);

  for path in vfs.files() {
    if path.as_str() == "Cargo.toml" {
      check_root_workspace_dep_bounds(vfs, path, &allowed_workspace_union, diagnostics)?;
    } else if path.as_str().ends_with("/Cargo.toml")
      && classify_stratum(&config.targets, path.as_str()) == Some(Stratum::S1)
    {
      check_single_s1_crate_manifest(vfs, path, config, &internal_by_package, diagnostics)?;
    }
  }
  for package_entry in &config.topology.zero_dep_npm_packages {
    if let Some(package_path) = vfs.find_file(package_entry.as_str()) {
      check_single_zero_dep_npm_package(vfs, package_path, diagnostics)?;
    }
  }
  Ok(())
}

fn check_s1_dependency_bounds_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  focused: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if focused == &config.general.project_manifest_path {
    let s1_by_package = collect_s1_targets_by_package(&config.targets);
    check_project_s1_allowed_deps_config(config, &s1_by_package, diagnostics);
  } else if focused.as_str() == "Cargo.toml" {
    let s1_by_package = collect_s1_targets_by_package(&config.targets);
    let allowed_workspace_union = collect_allowed_workspace_union(config, &s1_by_package);
    check_root_workspace_dep_bounds(vfs, focused, &allowed_workspace_union, diagnostics)?;
  } else if focused.as_str().ends_with("/Cargo.toml")
    && classify_stratum(&config.targets, focused.as_str()) == Some(Stratum::S1)
  {
    let s1_by_package = collect_s1_targets_by_package(&config.targets);
    let internal_by_package = collect_internal_s1_deps_by_package(&config.targets, &s1_by_package);
    check_single_s1_crate_manifest(vfs, focused, config, &internal_by_package, diagnostics)?;
  } else if config.topology.zero_dep_npm_packages.contains(focused) {
    check_single_zero_dep_npm_package(vfs, focused, diagnostics)?;
  }
  Ok(())
}

fn check_stratum_import_entry(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  py_index: Option<&PythonStratumIndex<'_>>,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let Some(from_stratum) = classify_stratum(&config.targets, path.as_str()) else {
    return Ok(());
  };
  if path.as_str() == "Cargo.toml" {
    let raw = vfs.read_utf8(path)?;
    return check_root_workspace_manifest_strata(path, raw, config, diagnostics);
  }
  if from_stratum == Stratum::S2 {
    return Ok(());
  }
  if path.as_str().ends_with("/Cargo.toml") {
    let raw = vfs.read_utf8(path)?;
    check_cargo_manifest_strata(path, from_stratum, raw, config, diagnostics)?;
  } else if path.has_extension("ts") {
    let raw = vfs.read_utf8(path)?;
    for spec in extract_ts_import_specifiers(path.as_str(), raw) {
      if let Some(target) = resolve_ts_import_target(vfs, path, &spec)
        && let Some(to_stratum) = classify_stratum(&config.targets, target.as_str())
        && to_stratum != from_stratum
      {
        diagnostics.push(Diagnostic::error(
          path,
          1,
          RULE_STRATUM_ISOLATION,
          format!(
            "Stratum {from_stratum:?} module '{path}' cannot import {to_stratum:?} module '{target}'."
          ),
        ));
      }
    }
  } else if path.has_extension("py")
    && let Some(index) = py_index
  {
    let raw = vfs.read_utf8(path)?;
    index.check_file(path, from_stratum, raw, diagnostics);
  }
  Ok(())
}

fn check_root_workspace_manifest_strata(
  manifest_path: &RepoPath,
  raw_toml: &str,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let parsed: toml::Value = toml::from_str(raw_toml).map_err(|error| TarskiError::Parse {
    path: manifest_path.clone(),
    message: error.to_string(),
  })?;
  let Some(workspace) = parsed.get("workspace").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let excludes_tarski = workspace
    .get("exclude")
    .and_then(toml::Value::as_array)
    .is_some_and(|array| array.iter().any(|v| v.as_str() == Some("tools/tarski")));
  if !excludes_tarski {
    diagnostics.push(Diagnostic::error(
      manifest_path,
      1,
      RULE_STRATUM_ISOLATION,
      "Root `Cargo.toml` `[workspace].exclude` must isolate Stratum S0 `tools/tarski`.",
    ));
  }
  if let Some(members) = workspace.get("members").and_then(toml::Value::as_array) {
    for member in members.iter().filter_map(toml::Value::as_str) {
      let manifest = format!("{}/Cargo.toml", normalize_relative_path(member));
      if classify_stratum(&config.targets, &manifest) != Some(Stratum::S1) {
        diagnostics.push(Diagnostic::error(
          manifest_path,
          1,
          RULE_STRATUM_ISOLATION,
          format!("Root S1 `[workspace].members` entry '{member}' is outside Stratum S1."),
        ));
      }
    }
  }
  if let Some(workspace_deps) = workspace.get("dependencies").and_then(toml::Value::as_table) {
    for (dep_name, value) in workspace_deps {
      if let Some(dep_path) = value.get("path").and_then(toml::Value::as_str) {
        let target = format!("{}/Cargo.toml", resolve_posix_join("", dep_path));
        if classify_stratum(&config.targets, &target) != Some(Stratum::S1) {
          diagnostics.push(Diagnostic::error(
            manifest_path,
            1,
            RULE_STRATUM_ISOLATION,
            format!(
              "Root S1 `[workspace.dependencies]` cannot reference non-S1 crate '{dep_name}'."
            ),
          ));
        }
      }
    }
  }
  Ok(())
}

fn check_cargo_manifest_strata(
  path: &RepoPath,
  from_stratum: Stratum,
  raw_toml: &str,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let parsed: toml::Value = toml::from_str(raw_toml)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let parent_dir = path.parent_dir();
  for (_section_label, table) in collect_cargo_dep_tables(&parsed, true) {
    for (dep_name, value) in table {
      if let Some(dep_path) = value.get("path").and_then(toml::Value::as_str) {
        let resolved = resolve_posix_join(parent_dir, dep_path);
        let manifest_target = format!("{resolved}/Cargo.toml");
        if let Some(to_stratum) = classify_stratum(&config.targets, &manifest_target)
          && to_stratum != from_stratum
        {
          diagnostics.push(Diagnostic::error(
            path,
            1,
            RULE_STRATUM_ISOLATION,
            format!(
              "Stratum {from_stratum:?} manifest '{path}' cannot depend on {to_stratum:?} crate '{dep_name}'."
            ),
          ));
        }
      }
    }
  }
  Ok(())
}

fn collect_s1_targets_by_package(targets: &[TargetSpec]) -> BTreeMap<&str, &TargetSpec> {
  targets
    .iter()
    .filter(|t| t.stratum == Stratum::S1)
    .filter_map(|t| t.cargo_package.as_deref().map(|package| (package, t)))
    .collect()
}

fn check_project_s1_allowed_deps_config(
  config: &TarskiConfig,
  s1_by_package: &BTreeMap<&str, &TargetSpec>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  for (crate_name, external_set) in &config.topology.s1_crate_allowed_deps {
    for dep in external_set {
      if s1_by_package.contains_key(dep.as_str()) {
        diagnostics.push(Diagnostic::error(
          &config.general.project_manifest_path,
          1,
          "s1-dependency-bound",
          format!(
            "Internal S1 crate '{dep}' in `[topology.s1_crate_allowed_deps].{crate_name}` must be declared solely via `[[targets]].deps`."
          ),
        ));
      }
    }
  }
}

fn collect_allowed_workspace_union<'a>(
  config: &'a TarskiConfig,
  s1_by_package: &BTreeMap<&'a str, &'a TargetSpec>,
) -> BTreeSet<&'a str> {
  let mut union: BTreeSet<&str> = config
    .topology
    .s1_crate_allowed_deps
    .values()
    .flat_map(|set| set.iter().map(String::as_str))
    .collect();
  union.extend(s1_by_package.keys().copied());
  union
}

fn collect_internal_s1_deps_by_package<'a>(
  targets: &'a [TargetSpec],
  s1_by_package: &BTreeMap<&'a str, &'a TargetSpec>,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
  let target_by_id: BTreeMap<&str, &TargetSpec> =
    targets.iter().map(|t| (t.id.as_str(), t)).collect();
  s1_by_package
    .iter()
    .map(|(&package, &owner)| {
      let deps: BTreeSet<&str> = owner
        .deps
        .iter()
        .filter_map(|dep_id| target_by_id.get(dep_id.as_str()))
        .filter(|dep_t| dep_t.stratum == Stratum::S1)
        .filter_map(|dep_t| dep_t.cargo_package.as_deref())
        .collect();
      (package, deps)
    })
    .collect()
}

fn check_root_workspace_dep_bounds(
  vfs: &RepoVfs,
  path: &RepoPath,
  allowed_workspace_union: &BTreeSet<&str>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let raw = vfs.read_utf8(path)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  if let Some(workspace_deps) =
    parsed.get("workspace").and_then(|w| w.get("dependencies")).and_then(toml::Value::as_table)
  {
    for dep in workspace_deps.keys() {
      if !allowed_workspace_union.contains(dep.as_str()) {
        diagnostics.push(Diagnostic::error(
          path,
          1,
          "s1-dependency-bound",
          format!("Unregistered `[workspace.dependencies]` entry '{dep}' in root Cargo.toml."),
        ));
      }
    }
  }
  Ok(())
}

fn check_single_s1_crate_manifest(
  vfs: &RepoVfs,
  path: &RepoPath,
  config: &TarskiConfig,
  internal_by_package: &BTreeMap<&str, BTreeSet<&str>>,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let raw = vfs.read_utf8(path)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
  let Some(package_name) =
    parsed.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
  else {
    return Ok(());
  };
  let Some(external_allowed) = config.topology.s1_crate_allowed_deps.get(package_name) else {
    diagnostics.push(Diagnostic::error(
      path,
      1,
      "s1-dependency-bound",
      format!(
        "Unregistered S1 crate '{package_name}'; declare allowed external deps in `{}`.",
        config.general.project_manifest_path
      ),
    ));
    return Ok(());
  };
  let internal_allowed = internal_by_package.get(package_name);
  for (section_label, table) in collect_cargo_dep_tables(&parsed, false) {
    for dep in table.keys() {
      if !external_allowed.contains(dep)
        && !internal_allowed.is_some_and(|set| set.contains(dep.as_str()))
      {
        diagnostics.push(Diagnostic::error(
          path,
          1,
          "s1-dependency-bound",
          format!("Forbidden `{section_label}` dependency '{dep}' in S1 crate '{package_name}'."),
        ));
      }
    }
  }
  Ok(())
}

fn check_single_zero_dep_npm_package(
  vfs: &RepoVfs,
  package_path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let raw = vfs.read_utf8(package_path)?;
  let json: serde_json::Value = serde_json::from_str(raw).map_err(|error| TarskiError::Parse {
    path: package_path.clone(),
    message: error.to_string(),
  })?;
  if let Some(deps) = json.get("dependencies").and_then(serde_json::Value::as_object)
    && !deps.is_empty()
  {
    diagnostics.push(Diagnostic::error(
      package_path,
      1,
      "s1-dependency-bound",
      format!("Stratum S1 package `{package_path}` must have zero runtime `dependencies`."),
    ));
  }
  Ok(())
}

fn extract_ts_import_specifiers(path: &str, source: &str) -> Vec<String> {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path) else {
    return Vec::new();
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let mut out = Vec::new();
  for statement in &parsed.program.body {
    if let Some(module_declaration) = statement.as_module_declaration() {
      match module_declaration {
        ModuleDeclaration::ImportDeclaration(import_declaration) => {
          out.push(import_declaration.source.value.display().to_string());
        }
        ModuleDeclaration::ExportAllDeclaration(exp) => {
          out.push(exp.source.value.display().to_string());
        }
        ModuleDeclaration::ExportFromDeclaration(exp) => {
          out.push(exp.source.value.display().to_string());
        }
        _ => {}
      }
    }
  }
  out
}

fn resolve_ts_import_target(
  vfs: &RepoVfs,
  from_path: &RepoPath,
  specifier: &str,
) -> Option<RepoPath> {
  if !specifier.starts_with('.') {
    return None;
  }
  let joined = resolve_posix_join(from_path.parent_dir(), specifier);
  if let Some(target) = vfs.find_file(&joined) {
    return Some(target.clone());
  }
  let with_ts = format!("{joined}.ts");
  vfs.find_file(&with_ts).cloned()
}
