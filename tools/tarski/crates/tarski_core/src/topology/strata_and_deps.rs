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
use crate::diagnostics::{Diagnostic, LintError, RepoPath, normalize_rel_path};
use crate::tarjan::insert_undirected_pair;
use crate::toml_scan::collect_cargo_dep_tables;
use crate::vfs::RepoVfs;

#[must_use]
pub fn collect_static_import_pairs(vfs: &RepoVfs) -> BTreeSet<(RepoPath, RepoPath)> {
  let mut pairs = BTreeSet::new();
  for rel in vfs.files() {
    if rel.has_ext("ts")
      && let Ok(src) = vfs.read_utf8(rel)
    {
      for spec in extract_ts_import_specifiers(rel.as_str(), src) {
        if let Some(target) = resolve_ts_import_target(vfs, rel, &spec) {
          insert_undirected_pair(&mut pairs, rel, &target);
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
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if cfg.targets.is_empty() {
    return Ok(());
  }
  let files = vfs.files();
  let py_index = PythonStratumIndex::new(files, &cfg.targets);
  for rel in files {
    check_stratum_import_entry(vfs, cfg, Some(&py_index), rel, diags)?;
  }
  Ok(())
}

pub(super) fn check_single_stratum_import_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if cfg.targets.is_empty()
    || !(rel.as_str() == "Cargo.toml"
      || rel.as_str().ends_with("/Cargo.toml")
      || rel.has_ext("ts")
      || rel.has_ext("py"))
  {
    return Ok(());
  }
  if rel.has_ext("py") {
    let py_index = PythonStratumIndex::new(vfs.files(), &cfg.targets);
    check_stratum_import_entry(vfs, cfg, Some(&py_index), rel, diags)
  } else {
    check_stratum_import_entry(vfs, cfg, None, rel, diags)
  }
}

pub(super) fn check_s1_dependency_bounds(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  focus_file: Option<&RepoPath>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if let Some(focused) = focus_file {
    return check_s1_dependency_bounds_file(vfs, cfg, focused, diags);
  }
  let s1_by_pkg = collect_s1_targets_by_pkg(&cfg.targets);
  check_project_s1_allowed_deps_config(cfg, &s1_by_pkg, diags);
  let allowed_ws_union = collect_allowed_ws_union(cfg, &s1_by_pkg);
  let internal_by_pkg = collect_internal_s1_deps_by_pkg(&cfg.targets, &s1_by_pkg);

  for rel in vfs.files() {
    if rel.as_str() == "Cargo.toml" {
      check_root_workspace_dep_bounds(vfs, rel, &allowed_ws_union, diags)?;
    } else if rel.as_str().ends_with("/Cargo.toml")
      && classify_stratum(&cfg.targets, rel.as_str()) == Some(Stratum::S1)
    {
      check_single_s1_crate_manifest(vfs, rel, cfg, &internal_by_pkg, diags)?;
    }
  }
  for pkg_rel in &cfg.topology.zero_dep_npm_packages {
    if let Some(pkg_path) = vfs.find_file(pkg_rel.as_str()) {
      check_single_zero_dep_npm_package(vfs, pkg_path, diags)?;
    }
  }
  Ok(())
}

fn check_s1_dependency_bounds_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  focused: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if focused == &cfg.general.project_manifest_path {
    let s1_by_pkg = collect_s1_targets_by_pkg(&cfg.targets);
    check_project_s1_allowed_deps_config(cfg, &s1_by_pkg, diags);
  } else if focused.as_str() == "Cargo.toml" {
    let s1_by_pkg = collect_s1_targets_by_pkg(&cfg.targets);
    let allowed_ws_union = collect_allowed_ws_union(cfg, &s1_by_pkg);
    check_root_workspace_dep_bounds(vfs, focused, &allowed_ws_union, diags)?;
  } else if focused.as_str().ends_with("/Cargo.toml")
    && classify_stratum(&cfg.targets, focused.as_str()) == Some(Stratum::S1)
  {
    let s1_by_pkg = collect_s1_targets_by_pkg(&cfg.targets);
    let internal_by_pkg = collect_internal_s1_deps_by_pkg(&cfg.targets, &s1_by_pkg);
    check_single_s1_crate_manifest(vfs, focused, cfg, &internal_by_pkg, diags)?;
  } else if cfg.topology.zero_dep_npm_packages.contains(focused) {
    check_single_zero_dep_npm_package(vfs, focused, diags)?;
  }
  Ok(())
}

fn check_stratum_import_entry(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  py_index: Option<&PythonStratumIndex<'_>>,
  rel: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(from_stratum) = classify_stratum(&cfg.targets, rel.as_str()) else {
    return Ok(());
  };
  if rel.as_str() == "Cargo.toml" {
    let raw = vfs.read_utf8(rel)?;
    return check_root_workspace_manifest_strata(rel, raw, cfg, diags);
  }
  if from_stratum == Stratum::S2 {
    return Ok(());
  }
  if rel.as_str().ends_with("/Cargo.toml") {
    let raw = vfs.read_utf8(rel)?;
    check_cargo_manifest_strata(rel, from_stratum, raw, cfg, diags)?;
  } else if rel.has_ext("ts") {
    let raw = vfs.read_utf8(rel)?;
    for spec in extract_ts_import_specifiers(rel.as_str(), raw) {
      if let Some(target) = resolve_ts_import_target(vfs, rel, &spec)
        && let Some(to_stratum) = classify_stratum(&cfg.targets, target.as_str())
        && to_stratum != from_stratum
      {
        diags.push(Diagnostic::error(
          rel,
          1,
          RULE_STRATUM_ISOLATION,
          format!(
            "Stratum {from_stratum:?} module '{rel}' cannot import {to_stratum:?} module '{target}'."
          ),
        ));
      }
    }
  } else if rel.has_ext("py")
    && let Some(index) = py_index
  {
    let raw = vfs.read_utf8(rel)?;
    index.check_file(rel, from_stratum, raw, diags);
  }
  Ok(())
}

fn check_root_workspace_manifest_strata(
  manifest_path: &RepoPath,
  raw_toml: &str,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw_toml)
    .map_err(|err| LintError::Parse { path: manifest_path.clone(), message: err.to_string() })?;
  let Some(ws) = parsed.get("workspace").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let excludes_tarski = ws
    .get("exclude")
    .and_then(toml::Value::as_array)
    .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("tools/tarski")));
  if !excludes_tarski {
    diags.push(Diagnostic::error(
      manifest_path,
      1,
      RULE_STRATUM_ISOLATION,
      "Root `Cargo.toml` `[workspace].exclude` must isolate Stratum S0 `tools/tarski`.",
    ));
  }
  if let Some(members) = ws.get("members").and_then(toml::Value::as_array) {
    for member in members.iter().filter_map(toml::Value::as_str) {
      let manifest = format!("{}/Cargo.toml", normalize_rel_path(member));
      if classify_stratum(&cfg.targets, &manifest) != Some(Stratum::S1) {
        diags.push(Diagnostic::error(
          manifest_path,
          1,
          RULE_STRATUM_ISOLATION,
          format!("Root S1 `[workspace].members` entry '{member}' is outside Stratum S1."),
        ));
      }
    }
  }
  if let Some(ws_deps) = ws.get("dependencies").and_then(toml::Value::as_table) {
    for (dep_name, val) in ws_deps {
      if let Some(dep_path) = val.get("path").and_then(toml::Value::as_str) {
        let target = format!("{}/Cargo.toml", resolve_posix_join("", dep_path));
        if classify_stratum(&cfg.targets, &target) != Some(Stratum::S1) {
          diags.push(Diagnostic::error(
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
  rel: &RepoPath,
  from_stratum: Stratum,
  raw_toml: &str,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw_toml)
    .map_err(|err| LintError::Parse { path: rel.clone(), message: err.to_string() })?;
  let parent_dir = rel.parent_dir();
  for (_sec_label, table) in collect_cargo_dep_tables(&parsed, true) {
    for (dep_name, val) in table {
      if let Some(dep_path) = val.get("path").and_then(toml::Value::as_str) {
        let resolved = resolve_posix_join(parent_dir, dep_path);
        let manifest_target = format!("{resolved}/Cargo.toml");
        if let Some(to_stratum) = classify_stratum(&cfg.targets, &manifest_target)
          && to_stratum != from_stratum
        {
          diags.push(Diagnostic::error(
            rel,
            1,
            RULE_STRATUM_ISOLATION,
            format!(
              "Stratum {from_stratum:?} manifest '{rel}' cannot depend on {to_stratum:?} crate '{dep_name}'."
            ),
          ));
        }
      }
    }
  }
  Ok(())
}

fn collect_s1_targets_by_pkg(targets: &[TargetSpec]) -> BTreeMap<&str, &TargetSpec> {
  targets
    .iter()
    .filter(|t| t.stratum == Stratum::S1)
    .filter_map(|t| t.cargo_package.as_deref().map(|pkg| (pkg, t)))
    .collect()
}

fn check_project_s1_allowed_deps_config(
  cfg: &TarskiConfig,
  s1_by_pkg: &BTreeMap<&str, &TargetSpec>,
  diags: &mut Vec<Diagnostic>,
) {
  for (crate_name, ext_set) in &cfg.topology.s1_crate_allowed_deps {
    for dep in ext_set {
      if s1_by_pkg.contains_key(dep.as_str()) {
        diags.push(Diagnostic::error(
          &cfg.general.project_manifest_path,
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

fn collect_allowed_ws_union<'a>(
  cfg: &'a TarskiConfig,
  s1_by_pkg: &BTreeMap<&'a str, &'a TargetSpec>,
) -> BTreeSet<&'a str> {
  let mut union: BTreeSet<&str> = cfg
    .topology
    .s1_crate_allowed_deps
    .values()
    .flat_map(|set| set.iter().map(String::as_str))
    .collect();
  union.extend(s1_by_pkg.keys().copied());
  union
}

fn collect_internal_s1_deps_by_pkg<'a>(
  targets: &'a [TargetSpec],
  s1_by_pkg: &BTreeMap<&'a str, &'a TargetSpec>,
) -> BTreeMap<&'a str, BTreeSet<&'a str>> {
  let target_by_id: BTreeMap<&str, &TargetSpec> =
    targets.iter().map(|t| (t.id.as_str(), t)).collect();
  s1_by_pkg
    .iter()
    .map(|(&pkg, &owner)| {
      let deps: BTreeSet<&str> = owner
        .deps
        .iter()
        .filter_map(|dep_id| target_by_id.get(dep_id.as_str()))
        .filter(|dep_t| dep_t.stratum == Stratum::S1)
        .filter_map(|dep_t| dep_t.cargo_package.as_deref())
        .collect();
      (pkg, deps)
    })
    .collect()
}

fn check_root_workspace_dep_bounds(
  vfs: &RepoVfs,
  rel: &RepoPath,
  allowed_ws_union: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: rel.clone(), message: err.to_string() })?;
  if let Some(ws_deps) =
    parsed.get("workspace").and_then(|w| w.get("dependencies")).and_then(toml::Value::as_table)
  {
    for dep in ws_deps.keys() {
      if !allowed_ws_union.contains(dep.as_str()) {
        diags.push(Diagnostic::error(
          rel,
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
  rel: &RepoPath,
  cfg: &TarskiConfig,
  internal_by_pkg: &BTreeMap<&str, BTreeSet<&str>>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: rel.clone(), message: err.to_string() })?;
  let Some(pkg_name) =
    parsed.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
  else {
    return Ok(());
  };
  let Some(ext_allowed) = cfg.topology.s1_crate_allowed_deps.get(pkg_name) else {
    diags.push(Diagnostic::error(
      rel,
      1,
      "s1-dependency-bound",
      format!(
        "Unregistered S1 crate '{pkg_name}'; declare allowed external deps in `{}`.",
        cfg.general.project_manifest_path
      ),
    ));
    return Ok(());
  };
  let internal_allowed = internal_by_pkg.get(pkg_name);
  for (sec_label, table) in collect_cargo_dep_tables(&parsed, false) {
    for dep in table.keys() {
      if !ext_allowed.contains(dep)
        && !internal_allowed.is_some_and(|set| set.contains(dep.as_str()))
      {
        diags.push(Diagnostic::error(
          rel,
          1,
          "s1-dependency-bound",
          format!("Forbidden `{sec_label}` dependency '{dep}' in S1 crate '{pkg_name}'."),
        ));
      }
    }
  }
  Ok(())
}

fn check_single_zero_dep_npm_package(
  vfs: &RepoVfs,
  pkg_path: &RepoPath,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(pkg_path)?;
  let json: serde_json::Value = serde_json::from_str(raw)
    .map_err(|err| LintError::Parse { path: pkg_path.clone(), message: err.to_string() })?;
  if let Some(deps) = json.get("dependencies").and_then(serde_json::Value::as_object)
    && !deps.is_empty()
  {
    diags.push(Diagnostic::error(
      pkg_path,
      1,
      "s1-dependency-bound",
      format!("Stratum S1 package `{pkg_path}` must have zero runtime `dependencies`."),
    ));
  }
  Ok(())
}

fn extract_ts_import_specifiers(rel: &str, source: &str) -> Vec<String> {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return Vec::new();
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let mut out = Vec::new();
  for stmt in &parsed.program.body {
    if let Some(mod_decl) = stmt.as_module_declaration() {
      match mod_decl {
        ModuleDeclaration::ImportDeclaration(imp) => {
          out.push(imp.source.value.display().to_string());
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
  from_rel: &RepoPath,
  specifier: &str,
) -> Option<RepoPath> {
  if !specifier.starts_with('.') {
    return None;
  }
  let joined = resolve_posix_join(from_rel.parent_dir(), specifier);
  if let Some(target) = vfs.find_file(&joined) {
    return Some(target.clone());
  }
  let with_ts = format!("{joined}.ts");
  vfs.find_file(&with_ts).cloned()
}
