//! Strata isolation, directory stem caps, S1 dependency bounds, and topology sub-verifiers.

mod config_fix;
mod config_sort;
mod cspell;
mod doc_parity;
mod manifest_freshness;
mod prop_tests;
mod python_strata;
mod target_dag;
mod test_layout;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::ModuleDeclaration;
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;

use self::python_strata::PythonStratumIndex;
use crate::config::{
  Stratum,
  TargetSpec,
  TarskiConfig,
  classify_stratum,
  collect_directory_stems,
  has_ext,
  resolve_posix_join,
};
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::tarjan::insert_undirected_pair;
use crate::toml_scan::collect_cargo_dep_tables;
use crate::vfs::RepoVfs;

/// Run stratum isolation, stem-cap, dependency-bound, and Target-DAG checks across `vfs`.
///
/// # Errors
///
/// Returns `LintError` when any inspected manifest, config, or source file cannot be decoded.
pub fn check_topology(vfs: &RepoVfs, cfg: &TarskiConfig) -> Result<Vec<Diagnostic>, LintError> {
  let files = vfs.files();
  let mut diags = Vec::new();
  let file_set: BTreeSet<&str> = files.iter().map(String::as_str).collect();

  check_filenames_barrels_and_extensions(cfg, files, &mut diags);
  check_file_budgets(vfs, cfg, &mut diags);
  check_directory_stems_and_empty_dirs(vfs, cfg, &mut diags);
  check_directory_naming(vfs, &mut diags);
  check_stratum_import_isolation(vfs, cfg, &mut diags)?;
  crate::rust_graph::check_rust_intra_crate_mod_cycles(vfs, &mut diags)?;
  check_s1_dependency_bounds(vfs, cfg, &mut diags)?;
  target_dag::check_target_dag_and_portability(vfs, cfg, &file_set, &mut diags)?;
  manifest_freshness::check_manifest_freshness(vfs, cfg, &file_set, &mut diags)?;
  test_layout::check_colocated_tests_and_it_roots(vfs, cfg, &file_set, &mut diags)?;
  test_layout::check_prod_tsconfig_test_exclusions(vfs, cfg, &file_set, &mut diags)?;
  prop_tests::check_property_test_hygiene(vfs, &mut diags)?;
  doc_parity::check_toolchain_and_duplicate_crate_parity(vfs, &file_set, &mut diags)?;
  doc_parity::check_agents_md_budget(vfs, cfg, &mut diags);
  doc_parity::check_markdown_links(vfs, cfg, &mut diags)?;
  doc_parity::check_doc_path_parity(vfs, cfg, &mut diags)?;
  doc_parity::check_doc_command_parity(vfs, cfg, &file_set, &mut diags)?;
  config_sort::check_config_sorting(vfs, cfg, &file_set, &mut diags)?;
  cspell::check_cspell_and_dictionaries(vfs, &mut diags)?;

  Ok(diags)
}

#[must_use]
pub fn collect_static_import_pairs(vfs: &RepoVfs) -> BTreeSet<(String, String)> {
  let files = vfs.files();
  let file_set: BTreeSet<String> = files.iter().cloned().collect();
  let mut pairs = BTreeSet::new();
  for rel in files {
    if has_ext(rel, "ts")
      && let Ok(src) = vfs.read_utf8(rel)
    {
      for spec in extract_ts_import_specifiers(rel, src) {
        if let Some(target) = resolve_ts_import_target(rel, &spec, &file_set) {
          insert_undirected_pair(&mut pairs, rel, &target);
        }
      }
    }
  }
  crate::rust_graph::collect_rust_mod_import_pairs(vfs, &mut pairs);
  python_strata::collect_python_import_pairs(vfs, &mut pairs);
  pairs
}

pub(crate) fn check_topology_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel_path: &str,
) -> Result<Vec<Diagnostic>, LintError> {
  let norm = normalize_rel_path(rel_path);
  let mut diags = Vec::new();
  let file_set: BTreeSet<&str> = vfs.files().iter().map(String::as_str).collect();
  check_filenames_barrels_and_extensions(cfg, std::slice::from_ref(&norm), &mut diags);
  check_directory_naming_for_file(vfs, &norm, &mut diags);
  check_single_file_budget(vfs, cfg, &norm, &mut diags);
  check_single_stratum_import_file(vfs, cfg, &norm, &mut diags)?;
  if is_s1_dep_bound_manifest(cfg, &norm) {
    check_s1_dependency_bounds(vfs, cfg, &mut diags)?;
  }
  target_dag::check_target_dag_and_portability_file(vfs, cfg, &file_set, &norm, &mut diags)?;
  manifest_freshness::check_manifest_freshness_file(vfs, cfg, &file_set, &norm, &mut diags)?;
  test_layout::check_test_layout_file(vfs, cfg, &file_set, &norm, &mut diags)?;
  prop_tests::check_property_test_hygiene_file(vfs, &norm, &mut diags)?;
  doc_parity::check_doc_parity_file(vfs, cfg, &file_set, &norm, &mut diags)?;
  config_sort::check_config_sorting_file(vfs, cfg, &norm, &mut diags)?;
  cspell::check_cspell_and_dictionaries_file(vfs, &norm, &mut diags)?;
  Ok(diags)
}

fn check_filenames_barrels_and_extensions(
  cfg: &TarskiConfig,
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) {
  for rel in files {
    let file_name = Path::new(rel).file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if cfg.general.banned_extensions.iter().any(|ext| file_name.ends_with(ext)) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "banned-extension",
        format!("File '{rel}' uses a banned extension; use strict `.ts` / `.rs` / `.py`."),
      ));
      continue;
    }
    if cfg.general.banned_barrel_filenames.iter().any(|b| b == file_name) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "banned-barrel",
        format!("Barrel entrypoint '{file_name}' is banned; use `plugin.ts` or direct modules."),
      ));
    }
    if is_code_file(file_name) && has_banned_hub_segment(file_name, &cfg.general.banned_hub_stems) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "banned-hub-stem",
        format!(
          "Grab-bag hub stem in '{file_name}' is banned; name the specific domain responsibility."
        ),
      ));
    }
    if is_code_file(file_name) && !is_valid_code_filename(file_name) {
      diags.push(Diagnostic::error(
        rel,
        1,
        "filename-snake-case",
        format!("Code filename '{file_name}' must use a `snake_case` stem."),
      ));
    }
  }
}

fn is_code_file(file_name: &str) -> bool {
  has_ext(file_name, "py") || has_ext(file_name, "rs") || has_ext(file_name, "ts")
}

fn has_banned_hub_segment(file_name: &str, banned: &[String]) -> bool {
  let without_ext = strip_known_code_ext(file_name);
  let base = without_ext.strip_suffix("_test").unwrap_or(without_ext);
  base.split(['.', '_']).any(|seg| banned.iter().any(|b| b == seg))
}

fn is_valid_code_filename(file_name: &str) -> bool {
  if matches!(file_name, "__init__.py" | "__main__.py")
    || file_name.ends_with(".config.ts")
    || file_name.ends_with(".d.ts")
  {
    return true;
  }
  let stem = strip_known_code_ext(file_name);
  !stem.is_empty()
    && stem.chars().next().is_some_and(|ch| ch.is_ascii_lowercase())
    && stem.chars().all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

fn strip_known_code_ext(file_name: &str) -> &str {
  file_name
    .strip_suffix(".d.ts")
    .or_else(|| file_name.strip_suffix(".ts"))
    .or_else(|| file_name.strip_suffix(".rs"))
    .or_else(|| file_name.strip_suffix(".py"))
    .unwrap_or(file_name)
}

fn check_file_budgets(vfs: &RepoVfs, cfg: &TarskiConfig, diags: &mut Vec<Diagnostic>) {
  if cfg.general.max_file_bytes.is_none() && cfg.general.max_file_lines.is_none() {
    return;
  }
  for rel in vfs.files() {
    check_single_file_budget(vfs, cfg, rel, diags);
  }
}

fn check_single_file_budget(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let max_bytes = cfg.general.max_file_bytes;
  let max_lines = cfg.general.max_file_lines;
  if (max_bytes.is_none() && max_lines.is_none()) || is_file_budget_exempt(rel, cfg) {
    return;
  }
  let Some(raw_bytes) = vfs.read_bytes(rel) else {
    return;
  };
  if let Some(limit) = max_bytes
    && raw_bytes.len() > limit
  {
    diags.push(Diagnostic::error(
      rel,
      1,
      "file-budget",
      format!(
        "File '{rel}' is {} bytes (> {limit}-byte `read_file` window ceiling); split along a cohesive domain seam.",
        raw_bytes.len()
      ),
    ));
  }
  if let Some(limit) = max_lines
    && let Ok(text) = std::str::from_utf8(raw_bytes)
  {
    let line_count = text.lines().count();
    if line_count > limit {
      diags.push(Diagnostic::error(
        rel,
        1,
        "file-budget",
        format!(
          "File '{rel}' has {line_count} lines (> {limit}-line `read_file` window ceiling); split along a cohesive domain seam."
        ),
      ));
    }
  }
}

fn is_file_budget_exempt(rel: &str, cfg: &TarskiConfig) -> bool {
  let file_name = Path::new(rel).file_name().and_then(|n| n.to_str()).unwrap_or_default();
  matches!(file_name, "Cargo.lock" | "package-lock.json" | "uv.lock" | "mise.lock")
    || rel == ".github/workflows/ci.yaml"
    || cfg.contracts.iter().any(|c| c.output == rel)
}

fn check_directory_stems_and_empty_dirs(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) {
  let stems_by_dir = collect_directory_stems(vfs.files(), cfg);
  let cap = cfg.general.max_directory_stems;
  for (dir, stems) in stems_by_dir {
    if stems.len() > cap {
      diags.push(Diagnostic::error(
        dir.clone(),
        1,
        "directory-stems",
        format!(
          "Directory '{dir}' has {} logical stems (> {cap}-stem ceiling); split along a domain sub-concept.",
          stems.len()
        ),
      ));
    }
  }

  for empty_dir in vfs.empty_dirs() {
    let watched = cfg
      .topology
      .checked_dir_roots
      .iter()
      .any(|root| empty_dir == root || empty_dir.starts_with(&format!("{root}/")));
    if watched {
      diags.push(Diagnostic::error(
        empty_dir.clone(),
        1,
        "no-empty-directory",
        format!("Empty directory '{empty_dir}' is forbidden."),
      ));
    }
  }
}

fn check_directory_naming(vfs: &RepoVfs, diags: &mut Vec<Diagnostic>) {
  for dir in collect_all_vfs_directories(vfs) {
    if let Some(message) = validate_directory_segment(vfs, &dir) {
      diags.push(Diagnostic::error(dir, 1, "dir-naming", message));
    }
  }
}

fn check_directory_naming_for_file(vfs: &RepoVfs, rel: &str, diags: &mut Vec<Diagnostic>) {
  let Some((parent_chain, _)) = rel.rsplit_once('/') else {
    return;
  };
  let mut prefix = String::with_capacity(parent_chain.len());
  for seg in parent_chain.split('/') {
    if !prefix.is_empty() {
      prefix.push('/');
    }
    prefix.push_str(seg);
    if let Some(message) = validate_directory_segment(vfs, &prefix) {
      diags.push(
        Diagnostic::error(rel.to_owned(), 1, "dir-naming", message).with_waiver_target(&prefix),
      );
    }
  }
}

fn collect_all_vfs_directories(vfs: &RepoVfs) -> BTreeSet<String> {
  let mut dirs = BTreeSet::new();
  for rel in vfs.files() {
    let mut cur = rel.as_str();
    while let Some((parent, _)) = cur.rsplit_once('/') {
      if parent.is_empty() || !dirs.insert(parent.to_owned()) {
        break;
      }
      cur = parent;
    }
  }
  for empty in vfs.empty_dirs() {
    let mut cur = empty.trim_matches('/');
    while !cur.is_empty() {
      dirs.insert(cur.to_owned());
      let Some((parent, _)) = cur.rsplit_once('/') else {
        break;
      };
      cur = parent;
    }
  }
  dirs
}

fn validate_directory_segment(vfs: &RepoVfs, dir_rel: &str) -> Option<String> {
  let (ancestors, seg) = match dir_rel.rsplit_once('/') {
    Some((parent, leaf)) => (Some(parent), leaf),
    None => (None, dir_rel),
  };
  let inside_code_tree = ancestors.is_some_and(|parent| {
    parent.split('/').any(|part| matches!(part, "benches" | "examples" | "src" | "tests"))
  });
  let is_cargo_or_py_pkg =
    vfs.is_file(&format!("{dir_rel}/Cargo.toml")) || vfs.is_file(&format!("{dir_rel}/__init__.py"));
  if inside_code_tree || seg.ends_with("_test") || is_cargo_or_py_pkg {
    if !is_snake_dir_segment(seg) {
      return Some(format!(
        "Directory '{dir_rel}' must use `snake_case` segment '{seg}' (Cargo/Python package, `src/`/`tests/` module tree, or `*_test` suite)."
      ));
    }
    return None;
  }

  let candidate = if ancestors.is_none() { seg.strip_prefix('.').unwrap_or(seg) } else { seg };
  if !is_kebab_dir_segment(candidate) {
    return Some(format!(
      "Directory '{dir_rel}' must use `kebab-case` segment '{seg}' outside Cargo/Python packages and `src/`/`tests/` trees."
    ));
  }
  None
}

fn is_snake_dir_segment(seg: &str) -> bool {
  !seg.is_empty()
    && seg.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
    && !seg.ends_with('_')
    && !seg.contains("__")
    && seg.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_kebab_dir_segment(seg: &str) -> bool {
  !seg.is_empty()
    && seg.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
    && !seg.ends_with('-')
    && !seg.contains("--")
    && seg.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

struct StratumImportLookup<'a> {
  file_set: BTreeSet<String>,
  py_index: PythonStratumIndex<'a>,
}

fn check_stratum_import_isolation(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if cfg.targets.is_empty() {
    return Ok(());
  }
  let files = vfs.files();
  let lookup = StratumImportLookup {
    file_set: files.iter().cloned().collect(),
    py_index: PythonStratumIndex::new(files, &cfg.targets),
  };
  for rel in files {
    check_stratum_import_entry(vfs, cfg, &lookup, rel, diags)?;
  }
  Ok(())
}

fn check_single_stratum_import_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if cfg.targets.is_empty()
    || !(rel == "Cargo.toml"
      || rel.ends_with("/Cargo.toml")
      || has_ext(rel, "ts")
      || has_ext(rel, "py"))
  {
    return Ok(());
  }
  let files = vfs.files();
  let lookup = StratumImportLookup {
    file_set: files.iter().cloned().collect(),
    py_index: PythonStratumIndex::new(files, &cfg.targets),
  };
  check_stratum_import_entry(vfs, cfg, &lookup, rel, diags)
}

fn check_stratum_import_entry(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  lookup: &StratumImportLookup<'_>,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(from_stratum) = classify_stratum(&cfg.targets, rel) else {
    return Ok(());
  };
  if rel == "Cargo.toml" {
    let raw = vfs.read_utf8(rel)?;
    return check_root_workspace_manifest_strata(raw, cfg, diags);
  }
  if from_stratum == Stratum::S2 {
    return Ok(());
  }
  if rel.ends_with("/Cargo.toml") {
    let raw = vfs.read_utf8(rel)?;
    check_cargo_manifest_strata(rel, from_stratum, raw, cfg, diags)?;
  } else if has_ext(rel, "ts") {
    let raw = vfs.read_utf8(rel)?;
    for spec in extract_ts_import_specifiers(rel, raw) {
      if let Some(target) = resolve_ts_import_target(rel, &spec, &lookup.file_set)
        && let Some(to_stratum) = classify_stratum(&cfg.targets, &target)
        && to_stratum != from_stratum
      {
        diags.push(Diagnostic::error(
          rel,
          1,
          "stratum-isolation",
          format!(
            "Stratum {from_stratum:?} module '{rel}' cannot import {to_stratum:?} module '{target}'."
          ),
        ));
      }
    }
  } else if has_ext(rel, "py") {
    let raw = vfs.read_utf8(rel)?;
    lookup.py_index.check_file(rel, from_stratum, raw, diags);
  }
  Ok(())
}

fn check_root_workspace_manifest_strata(
  raw_toml: &str,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw_toml)
    .map_err(|err| LintError::Parse { path: "Cargo.toml".to_owned(), message: err.to_string() })?;
  let Some(ws) = parsed.get("workspace").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let excludes_tarski = ws
    .get("exclude")
    .and_then(toml::Value::as_array)
    .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("tools/tarski")));
  if !excludes_tarski {
    diags.push(Diagnostic::error(
      "Cargo.toml",
      1,
      "stratum-isolation",
      "Root `Cargo.toml` `[workspace].exclude` must isolate Stratum S0 `tools/tarski`.",
    ));
  }
  if let Some(members) = ws.get("members").and_then(toml::Value::as_array) {
    for member in members.iter().filter_map(toml::Value::as_str) {
      let manifest = format!("{}/Cargo.toml", normalize_rel_path(member));
      if classify_stratum(&cfg.targets, &manifest) != Some(Stratum::S1) {
        diags.push(Diagnostic::error(
          "Cargo.toml",
          1,
          "stratum-isolation",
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
            "Cargo.toml",
            1,
            "stratum-isolation",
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
  rel: &str,
  from_stratum: Stratum,
  raw_toml: &str,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw_toml)
    .map_err(|err| LintError::Parse { path: rel.to_owned(), message: err.to_string() })?;
  let parent_dir =
    Path::new(rel).parent().map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
  for (_sec_label, table) in collect_cargo_dep_tables(&parsed, true) {
    for (dep_name, val) in table {
      if let Some(dep_path) = val.get("path").and_then(toml::Value::as_str) {
        let resolved = resolve_posix_join(&parent_dir, dep_path);
        let manifest_target = format!("{resolved}/Cargo.toml");
        if let Some(to_stratum) = classify_stratum(&cfg.targets, &manifest_target)
          && to_stratum != from_stratum
        {
          diags.push(Diagnostic::error(
            rel,
            1,
            "stratum-isolation",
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

fn is_s1_dep_bound_manifest(cfg: &TarskiConfig, rel: &str) -> bool {
  rel == "Cargo.toml"
    || (!cfg.general.project_manifest_path.is_empty() && rel == cfg.general.project_manifest_path)
    || (rel.ends_with("/Cargo.toml") && classify_stratum(&cfg.targets, rel) == Some(Stratum::S1))
    || cfg.topology.zero_dep_npm_packages.iter().any(|p| p == rel)
}

fn check_s1_dependency_bounds(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let target_by_id: BTreeMap<&str, &TargetSpec> =
    cfg.targets.iter().map(|t| (t.id.as_str(), t)).collect();
  let s1_by_pkg: BTreeMap<&str, &TargetSpec> = cfg
    .targets
    .iter()
    .filter(|t| t.stratum == Stratum::S1)
    .filter_map(|t| t.cargo_package.as_deref().map(|pkg| (pkg, t)))
    .collect();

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

  let mut allowed_ws_union: BTreeSet<&str> = cfg
    .topology
    .s1_crate_allowed_deps
    .values()
    .flat_map(|set| set.iter().map(String::as_str))
    .collect();
  allowed_ws_union.extend(s1_by_pkg.keys().copied());
  let internal_by_pkg: BTreeMap<&str, BTreeSet<&str>> = s1_by_pkg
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
    .collect();

  for rel in vfs.files() {
    if rel == "Cargo.toml" {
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
    } else if rel != "Cargo.toml"
      && rel.ends_with("/Cargo.toml")
      && classify_stratum(&cfg.targets, rel) == Some(Stratum::S1)
    {
      check_single_s1_crate_manifest(vfs, rel, cfg, &internal_by_pkg, diags)?;
    }
  }
  check_s1_zero_dep_npm_packages(vfs, cfg, diags)
}

fn check_single_s1_crate_manifest(
  vfs: &RepoVfs,
  rel: &str,
  cfg: &TarskiConfig,
  internal_by_pkg: &BTreeMap<&str, BTreeSet<&str>>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: rel.to_owned(), message: err.to_string() })?;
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

fn check_s1_zero_dep_npm_packages(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  for pkg_rel in &cfg.topology.zero_dep_npm_packages {
    if vfs.is_file(pkg_rel) {
      let raw = vfs.read_utf8(pkg_rel)?;
      let json: serde_json::Value = serde_json::from_str(raw)
        .map_err(|err| LintError::Parse { path: pkg_rel.clone(), message: err.to_string() })?;
      if let Some(deps) = json.get("dependencies").and_then(serde_json::Value::as_object)
        && !deps.is_empty()
      {
        diags.push(Diagnostic::error(
          pkg_rel.clone(),
          1,
          "s1-dependency-bound",
          format!("Stratum S1 package `{pkg_rel}` must have zero runtime `dependencies`."),
        ));
      }
    }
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
  from_rel: &str,
  specifier: &str,
  file_set: &BTreeSet<String>,
) -> Option<String> {
  if !specifier.starts_with('.') {
    return None;
  }
  let parent = Path::new(from_rel)
    .parent()
    .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
  let joined = resolve_posix_join(&parent, specifier);
  if file_set.contains(&joined) {
    return Some(joined);
  }
  let with_ts = format!("{joined}.ts");
  file_set.contains(&with_ts).then_some(with_ts)
}

#[cfg(test)]
#[path = "topology_test.rs"]
mod tests;
