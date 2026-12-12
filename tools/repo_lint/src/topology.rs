//! Strata isolation, directory stem caps, S1 dependency bounds, and topology sub-verifiers.

mod doc_parity;
mod rust_graph;
mod test_layout;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::ModuleDeclaration;
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;

use crate::config::{
  Diagnostic,
  LintError,
  RepoLintConfig,
  Stratum,
  classify_stratum,
  collect_directory_stems,
  has_ext,
  insert_undirected_pair,
  normalize_rel_path,
  read_utf8,
  resolve_posix_join,
};

const EMPTY_DIR_WATCH_ROOTS: &[&str] =
  &[".agents/skills", "crates", "docs", "fractal-explorer-ui/src", "tools"];

type CargoDepTable<'a> = (String, &'a toml::map::Map<String, toml::Value>);

pub(crate) fn check_topology(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
) -> Result<Vec<Diagnostic>, LintError> {
  let mut diags = Vec::new();
  let file_set: BTreeSet<&str> = files.iter().map(String::as_str).collect();

  check_filenames_barrels_and_extensions(cfg, files, &mut diags);
  check_directory_stems_and_empty_dirs(repo_root, cfg, files, &mut diags)?;
  check_stratum_import_isolation(repo_root, cfg, files, &mut diags)?;
  rust_graph::check_rust_intra_crate_mod_cycles(repo_root, files, &mut diags)?;
  check_s1_dependency_bounds(repo_root, cfg, files, &mut diags)?;
  test_layout::check_colocated_tests_and_it_roots(repo_root, cfg, files, &file_set, &mut diags)?;
  test_layout::check_prod_tsconfig_test_exclusions(repo_root, &file_set, &mut diags)?;
  doc_parity::check_toolchain_and_duplicate_crate_parity(repo_root, &file_set, &mut diags)?;
  doc_parity::check_agents_md_budget(repo_root, cfg, &mut diags)?;
  doc_parity::check_markdown_links(repo_root, files, &mut diags)?;

  Ok(diags)
}

pub(crate) fn collect_static_import_pairs(
  repo_root: &Path,
  files: &[String],
) -> BTreeSet<(String, String)> {
  let file_set: BTreeSet<String> = files.iter().cloned().collect();
  let mut pairs = BTreeSet::new();
  for rel in files {
    if has_ext(rel, "ts")
      && let Ok(src) = read_utf8(&repo_root.join(rel))
    {
      for spec in extract_ts_import_specifiers(rel, &src) {
        if let Some(target) = resolve_ts_import_target(rel, &spec, &file_set) {
          insert_undirected_pair(&mut pairs, rel, &target);
        }
      }
    }
  }
  rust_graph::collect_rust_mod_import_pairs(repo_root, files, &mut pairs);
  pairs
}

fn check_filenames_barrels_and_extensions(
  cfg: &RepoLintConfig,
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
  let base = without_ext
    .strip_suffix("_test")
    .or_else(|| without_ext.strip_suffix(".test"))
    .unwrap_or(without_ext);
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

fn check_directory_stems_and_empty_dirs(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let stems_by_dir = collect_directory_stems(files, cfg);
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

  for watch in EMPTY_DIR_WATCH_ROOTS {
    let root_dir = repo_root.join(watch);
    if root_dir.is_dir() {
      find_empty_dirs(repo_root, &root_dir, diags)?;
    }
  }
  Ok(())
}

fn find_empty_dirs(
  repo_root: &Path,
  dir: &Path,
  diags: &mut Vec<Diagnostic>,
) -> Result<bool, LintError> {
  let entries =
    fs::read_dir(dir).map_err(|source| LintError::Io { path: dir.to_path_buf(), source })?;
  let mut has_any_content = false;
  let mut child_dirs = Vec::new();
  for entry in entries {
    let entry = entry.map_err(|source| LintError::Io { path: dir.to_path_buf(), source })?;
    let name = entry.file_name().to_string_lossy().into_owned();
    if matches!(name.as_str(), "target" | "__pycache__" | "node_modules") {
      has_any_content = true;
      continue;
    }
    let path = entry.path();
    if path.is_file() {
      has_any_content = true;
    } else if path.is_dir() {
      child_dirs.push(path);
    }
  }
  child_dirs.sort();
  for sub in child_dirs {
    if find_empty_dirs(repo_root, &sub, diags)? {
      has_any_content = true;
    }
  }
  if !has_any_content && let Ok(rel) = dir.strip_prefix(repo_root) {
    let rel_str = normalize_rel_path(&rel.to_string_lossy());
    diags.push(Diagnostic::error(
      rel_str.clone(),
      1,
      "no-empty-directory",
      format!("Empty directory '{rel_str}' is forbidden."),
    ));
  }
  Ok(has_any_content)
}

fn check_stratum_import_isolation(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let file_set: BTreeSet<String> = files.iter().cloned().collect();
  for rel in files {
    let Some(from_stratum) = classify_stratum(&cfg.strata, rel) else {
      diags.push(Diagnostic::error(
        rel,
        1,
        "unclassified-stratum",
        format!("File '{rel}' does not match any [strata] s0/s1/s2 pattern in repo_lint.toml."),
      ));
      continue;
    };
    if rel == "Cargo.toml" {
      let raw = read_utf8(&repo_root.join(rel))?;
      check_root_workspace_manifest_strata(&raw, cfg, diags)?;
      continue;
    }
    if from_stratum == Stratum::S2 {
      continue;
    }
    if rel.ends_with("/Cargo.toml") {
      let raw = read_utf8(&repo_root.join(rel))?;
      check_cargo_manifest_strata(rel, from_stratum, &raw, cfg, diags)?;
    } else if has_ext(rel, "ts") {
      let raw = read_utf8(&repo_root.join(rel))?;
      for spec in extract_ts_import_specifiers(rel, &raw) {
        if let Some(target) = resolve_ts_import_target(rel, &spec, &file_set)
          && let Some(to_stratum) = classify_stratum(&cfg.strata, &target)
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
    }
  }
  Ok(())
}

fn check_root_workspace_manifest_strata(
  raw_toml: &str,
  cfg: &RepoLintConfig,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let parsed: toml::Value = toml::from_str(raw_toml)
    .map_err(|err| LintError::Parse { path: "Cargo.toml".to_owned(), message: err.to_string() })?;
  let Some(ws) = parsed.get("workspace").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let excludes_repo_lint = ws
    .get("exclude")
    .and_then(toml::Value::as_array)
    .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("tools/repo_lint")));
  if !excludes_repo_lint {
    diags.push(Diagnostic::error(
      "Cargo.toml",
      1,
      "stratum-isolation",
      "Root `Cargo.toml` `[workspace].exclude` must isolate Stratum S0 `tools/repo_lint`.",
    ));
  }
  if let Some(members) = ws.get("members").and_then(toml::Value::as_array) {
    for member in members.iter().filter_map(toml::Value::as_str) {
      let manifest = format!("{}/Cargo.toml", normalize_rel_path(member));
      if classify_stratum(&cfg.strata, &manifest) != Some(Stratum::S1) {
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
        if classify_stratum(&cfg.strata, &target) != Some(Stratum::S1) {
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
  cfg: &RepoLintConfig,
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
        if let Some(to_stratum) = classify_stratum(&cfg.strata, &manifest_target)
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

fn check_s1_dependency_bounds(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let allowed_union: BTreeSet<&str> = cfg
    .topology
    .s1_crate_allowed_deps
    .values()
    .flat_map(|set| set.iter().map(String::as_str))
    .collect();

  for rel in files {
    if rel == "Cargo.toml" {
      let raw = read_utf8(&repo_root.join(rel))?;
      let parsed: toml::Value = toml::from_str(&raw)
        .map_err(|err| LintError::Parse { path: rel.clone(), message: err.to_string() })?;
      if let Some(ws_deps) =
        parsed.get("workspace").and_then(|w| w.get("dependencies")).and_then(toml::Value::as_table)
      {
        for dep in ws_deps.keys() {
          if !allowed_union.contains(dep.as_str()) {
            diags.push(Diagnostic::error(
              rel,
              1,
              "s1-dependency-bound",
              format!("Unregistered `[workspace.dependencies]` entry '{dep}' in root Cargo.toml."),
            ));
          }
        }
      }
    } else if rel.starts_with("crates/") && rel.ends_with("/Cargo.toml") {
      let raw = read_utf8(&repo_root.join(rel))?;
      let parsed: toml::Value = toml::from_str(&raw)
        .map_err(|err| LintError::Parse { path: rel.clone(), message: err.to_string() })?;
      let Some(pkg_name) =
        parsed.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
      else {
        continue;
      };
      let Some(allowed) = cfg.topology.s1_crate_allowed_deps.get(pkg_name) else {
        diags.push(Diagnostic::error(
          rel,
          1,
          "s1-dependency-bound",
          format!("Unregistered S1 crate '{pkg_name}'; declare allowed deps in repo_lint.toml."),
        ));
        continue;
      };
      for (sec_label, table) in collect_cargo_dep_tables(&parsed, false) {
        for dep in table.keys() {
          if !allowed.contains(dep) {
            diags.push(Diagnostic::error(
              rel,
              1,
              "s1-dependency-bound",
              format!("Forbidden `{sec_label}` dependency '{dep}' in S1 crate '{pkg_name}'."),
            ));
          }
        }
      }
    }
  }

  let ui_pkg_rel = "fractal-explorer-ui/package.json";
  let ui_pkg_path = repo_root.join(ui_pkg_rel);
  if ui_pkg_path.is_file() {
    let raw = read_utf8(&ui_pkg_path)?;
    let json: serde_json::Value = serde_json::from_str(&raw)
      .map_err(|err| LintError::Parse { path: ui_pkg_rel.to_owned(), message: err.to_string() })?;
    if let Some(deps) = json.get("dependencies").and_then(serde_json::Value::as_object)
      && !deps.is_empty()
    {
      diags.push(Diagnostic::error(
        ui_pkg_rel,
        1,
        "s1-dependency-bound",
        "Frontend `fractal-explorer-ui/package.json` must have zero runtime `dependencies`.",
      ));
    }
  }
  Ok(())
}

fn collect_cargo_dep_tables(parsed: &toml::Value, include_dev: bool) -> Vec<CargoDepTable<'_>> {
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
