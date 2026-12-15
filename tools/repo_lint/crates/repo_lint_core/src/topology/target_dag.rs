//! Declarative `[[targets]]` acyclic DAG, stratum-edge, Cargo/Python sync, and portability gates.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::config::{
  RepoLintConfig,
  Stratum,
  TargetSpec,
  glob_matches,
  has_ext,
  resolve_posix_join,
  target_matches_path,
};
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::tarjan::find_cycles;
use crate::vfs::RepoVfs;

pub(super) type CargoDepTable<'a> = (String, &'a toml::map::Map<String, toml::Value>);

pub(super) fn check_target_dag_and_portability(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !cfg.targets.is_empty() {
    check_target_dag(vfs, cfg, file_set, diags)?;
  }
  check_project_portability(vfs, cfg, diags);
  Ok(())
}

pub(super) fn check_target_dag_and_portability_file(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  file_set: &BTreeSet<&str>,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !cfg.targets.is_empty() {
    if rel == cfg.general.project_manifest_path {
      check_target_dag(vfs, cfg, file_set, diags)?;
    } else {
      let single = [rel.to_owned()];
      validate_total_target_file_coverage(
        &cfg.general.project_manifest_path,
        &cfg.targets,
        &single,
        diags,
      );
      if has_ext(rel, "py") {
        let py_files: Vec<&str> =
          vfs.files().iter().map(String::as_str).filter(|p| has_ext(p, "py")).collect();
        let module_to_file = build_python_module_index(&py_files);
        verify_single_python_file_imports(vfs, &cfg.targets, rel, &module_to_file, diags)?;
      }
    }
  }
  check_single_file_portability(vfs, cfg, rel, diags);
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
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  file_set: &BTreeSet<&str>,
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
    validate_target_paths(manifest_rel, target, files, file_set, diags);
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

  verify_cargo_target_sync(vfs, manifest_rel, &cfg.targets, file_set, diags)?;
  verify_python_target_imports(vfs, &cfg.targets, diags)?;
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
  let matched = files.iter().any(|rel| target_matches_path(target, rel));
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
  manifest_rel: &str,
  targets: &[TargetSpec],
  files: &[String],
  diags: &mut Vec<Diagnostic>,
) {
  for rel in files {
    let is_owned = targets.iter().any(|target| target_matches_path(target, rel));
    if !is_owned {
      diags.push(Diagnostic::error(
        rel.clone(),
        1,
        "target-dag-unowned",
        format!(
          "File '{rel}' does not match any `[[targets]]` entry in `{manifest_rel}`; every tracked file must belong to at least one target."
        ),
      ));
    }
  }
}

fn verify_cargo_target_sync(
  vfs: &RepoVfs,
  manifest_rel: &str,
  targets: &[TargetSpec],
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let mut by_pkg: BTreeMap<&str, &TargetSpec> = BTreeMap::new();
  let mut by_manifest: BTreeMap<String, &TargetSpec> = BTreeMap::new();
  let mut manifests_to_check: BTreeSet<String> =
    file_set.iter().filter(|rel| rel.ends_with("/Cargo.toml")).map(|&rel| rel.to_owned()).collect();
  for target in targets {
    if let Some(pkg) = target.cargo_package.as_deref() {
      by_pkg.insert(pkg, target);
    }
    if let Some(manifest_path) = target.cargo_manifest.as_deref() {
      let norm = normalize_rel_path(manifest_path);
      by_manifest.insert(norm.clone(), target);
      manifests_to_check.insert(norm);
    }
  }

  for crate_manifest in manifests_to_check {
    if !vfs.is_file(&crate_manifest) {
      continue;
    }
    let parsed_crate: toml::Value = toml::from_str(vfs.read_utf8(&crate_manifest)?)
      .map_err(|err| LintError::Parse { path: crate_manifest.clone(), message: err.to_string() })?;
    let Some(pkg_name) =
      parsed_crate.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
    else {
      continue;
    };
    let owner_opt = by_manifest.get(&crate_manifest).or_else(|| by_pkg.get(pkg_name)).copied();
    let Some(owner_target) = owner_opt.filter(|target| {
      target.cargo_manifest.as_deref().map(normalize_rel_path).as_deref()
        == Some(crate_manifest.as_str())
        && target_matches_path(target, &crate_manifest)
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
      manifest_rel,
      &crate_manifest,
      pkg_name,
      &parsed_crate,
      owner_target,
      &by_pkg,
      &by_manifest,
      diags,
    );
  }
  Ok(())
}

#[expect(
  clippy::too_many_arguments,
  reason = "pure manifest verification helper passing borrowed indices"
)]
fn verify_single_cargo_manifest_deps(
  manifest_rel: &str,
  crate_manifest: &str,
  pkg_name: &str,
  parsed_crate: &toml::Value,
  owner_target: &TargetSpec,
  by_pkg: &BTreeMap<&str, &TargetSpec>,
  by_manifest: &BTreeMap<String, &TargetSpec>,
  diags: &mut Vec<Diagnostic>,
) {
  let declared_deps: BTreeSet<&str> = owner_target.deps.iter().map(String::as_str).collect();
  let parent_dir = Path::new(crate_manifest)
    .parent()
    .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
  let mut missing_targets: BTreeSet<&str> = BTreeSet::new();

  for (_sec, table) in collect_cargo_dep_tables(parsed_crate, true) {
    for (dep_key, dep_val) in table {
      let actual_pkg =
        dep_val.get("package").and_then(toml::Value::as_str).unwrap_or(dep_key.as_str());
      let resolved_target = dep_val.get("path").and_then(toml::Value::as_str).map_or_else(
        || by_pkg.get(actual_pkg).copied(),
        |rel_path| {
          let dep_manifest = format!("{}/Cargo.toml", resolve_posix_join(&parent_dir, rel_path));
          by_manifest.get(&dep_manifest).or_else(|| by_pkg.get(actual_pkg)).copied()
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
      manifest_rel,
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
  let py_files: Vec<&str> =
    vfs.files().iter().map(String::as_str).filter(|rel| has_ext(rel, "py")).collect();
  if py_files.is_empty() {
    return Ok(());
  }
  let module_to_file = build_python_module_index(&py_files);
  for &rel in &py_files {
    verify_single_python_file_imports(vfs, targets, rel, &module_to_file, diags)?;
  }
  Ok(())
}

fn verify_single_python_file_imports(
  vfs: &RepoVfs,
  targets: &[TargetSpec],
  rel: &str,
  module_to_file: &BTreeMap<String, &str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(owner_target) = targets.iter().find(|target| target_matches_path(target, rel)) else {
    return Ok(());
  };
  let declared_deps: BTreeSet<&str> = owner_target.deps.iter().map(String::as_str).collect();
  let src = vfs.read_utf8(rel)?;
  let mut reported: BTreeSet<String> = BTreeSet::new();
  for (stmt_line, stmt) in extract_python_logical_statements(src) {
    for imported_rel in resolve_python_statement_imports(rel, &stmt, module_to_file) {
      let Some(to_target) = targets.iter().find(|target| target_matches_path(target, imported_rel))
      else {
        continue;
      };
      if to_target.id != owner_target.id
        && !declared_deps.contains(to_target.id.as_str())
        && reported.insert(to_target.id.clone())
      {
        diags.push(Diagnostic::error(
          rel,
          stmt_line,
          "target-dag-python-sync",
          format!(
            "Target '{}' module '{rel}' imports '{imported_rel}' (target '{}') without declaring '{}' in `[[targets]].deps`.",
            owner_target.id, to_target.id, to_target.id
          ),
        ));
      }
    }
  }
  Ok(())
}

fn build_python_module_index<'a>(py_files: &[&'a str]) -> BTreeMap<String, &'a str> {
  let mut index = BTreeMap::new();
  for &rel in py_files {
    let without_py = rel.strip_suffix(".py").unwrap_or(rel);
    if without_py != "__init__" {
      let mod_rel = without_py.strip_suffix("/__init__").unwrap_or(without_py);
      index.insert(mod_rel.replace('/', "."), rel);
    }
    if let Some((_, after_scripts)) = without_py.rsplit_once("/scripts/")
      && after_scripts != "__init__"
    {
      let script_mod =
        after_scripts.strip_suffix("/__init__").unwrap_or(after_scripts).replace('/', ".");
      index.entry(script_mod).or_insert(rel);
    }
  }
  index
}

fn extract_python_logical_statements(src: &str) -> Vec<(usize, String)> {
  let bytes = src.as_bytes();
  let mut out = Vec::new();
  let mut idx = 0usize;
  let mut line = 1usize;
  let mut paren_depth = 0usize;
  let mut stmt_start_line = 1usize;
  let mut current = String::new();

  while idx < bytes.len() {
    if bytes[idx..].starts_with(b"\"\"\"") || bytes[idx..].starts_with(b"'''") {
      if current.trim().is_empty() {
        stmt_start_line = line;
      }
      current.push_str("\"\"");
      let (next_idx, next_line) = skip_triple_quoted_py_string(bytes, idx, line);
      idx = next_idx;
      line = next_line;
    } else if matches!(bytes[idx], b'"' | b'\'') {
      if current.trim().is_empty() {
        stmt_start_line = line;
      }
      current.push_str("\"\"");
      let (next_idx, next_line) = skip_single_quoted_py_string(bytes, idx, line);
      idx = next_idx;
      line = next_line;
    } else if bytes[idx] == b'#' {
      while idx < bytes.len() && bytes[idx] != b'\n' {
        idx += 1;
      }
    } else if bytes[idx] == b'\\' && bytes.get(idx + 1) == Some(&b'\n') {
      line += 1;
      idx += 2;
      current.push(' ');
    } else if bytes[idx] == b'\\'
      && bytes.get(idx + 1) == Some(&b'\r')
      && bytes.get(idx + 2) == Some(&b'\n')
    {
      line += 1;
      idx += 3;
      current.push(' ');
    } else if matches!(bytes[idx], b'(' | b'[' | b'{') {
      if current.trim().is_empty() {
        stmt_start_line = line;
      }
      paren_depth += 1;
      current.push(' ');
      idx += 1;
    } else if matches!(bytes[idx], b')' | b']' | b'}') {
      paren_depth = paren_depth.saturating_sub(1);
      current.push(' ');
      idx += 1;
    } else if matches!(bytes[idx], b'\n' | b';') && paren_depth == 0 {
      let trimmed = current.trim();
      if !trimmed.is_empty() {
        out.push((stmt_start_line, trimmed.to_owned()));
      }
      current.clear();
      if bytes[idx] == b'\n' {
        line += 1;
      }
      idx += 1;
      stmt_start_line = line;
    } else if bytes[idx] == b'\n' {
      line += 1;
      current.push(' ');
      idx += 1;
    } else {
      let ch = src[idx..].chars().next().unwrap_or('\0');
      if current.trim().is_empty() && !ch.is_whitespace() {
        stmt_start_line = line;
      }
      current.push(ch);
      idx += ch.len_utf8().max(1);
    }
  }
  let trailing = current.trim();
  if !trailing.is_empty() {
    out.push((stmt_start_line, trailing.to_owned()));
  }
  out
}

fn skip_triple_quoted_py_string(bytes: &[u8], start: usize, mut line: usize) -> (usize, usize) {
  let delim = &bytes[start..start + 3];
  let mut idx = start + 3;
  while idx < bytes.len() {
    if bytes[idx] == b'\\' {
      if bytes.get(idx + 1) == Some(&b'\n') {
        line += 1;
      }
      idx = (idx + 2).min(bytes.len());
    } else if bytes[idx..].starts_with(delim) {
      return (idx + 3, line);
    } else {
      if bytes[idx] == b'\n' {
        line += 1;
      }
      idx += 1;
    }
  }
  (bytes.len(), line)
}

fn skip_single_quoted_py_string(bytes: &[u8], start: usize, mut line: usize) -> (usize, usize) {
  let quote = bytes[start];
  let mut idx = start + 1;
  while idx < bytes.len() {
    if bytes[idx] == b'\\' {
      if bytes.get(idx + 1) == Some(&b'\n') {
        line += 1;
      }
      idx = (idx + 2).min(bytes.len());
    } else if bytes[idx] == quote || bytes[idx] == b'\n' {
      if bytes[idx] == b'\n' {
        line += 1;
      }
      return (idx + 1, line);
    } else {
      idx += 1;
    }
  }
  (bytes.len(), line)
}

fn resolve_python_statement_imports<'a>(
  rel: &str,
  stmt: &str,
  module_to_file: &BTreeMap<String, &'a str>,
) -> Vec<&'a str> {
  let mut resolved = Vec::new();
  if let Some(rest) = stmt.strip_prefix("import ") {
    for part in rest.split(',') {
      if let Some(mod_name) = part.split_whitespace().next()
        && let Some(&target_rel) = module_to_file.get(mod_name)
      {
        resolved.push(target_rel);
      }
    }
  } else if let Some(rest) = stmt.strip_prefix("from ")
    && let Some((raw_mod, raw_names)) = rest.split_once(" import ")
    && let Some(base_mod) = resolve_python_from_base(rel, raw_mod.trim())
  {
    for part in raw_names.split(',') {
      let Some(ident) = part.split_whitespace().next() else {
        continue;
      };
      if ident == "*" {
        if let Some(&target_rel) = module_to_file.get(&base_mod) {
          resolved.push(target_rel);
        }
        continue;
      }
      let qualified =
        if base_mod.is_empty() { ident.to_owned() } else { format!("{base_mod}.{ident}") };
      if let Some(&target_rel) = module_to_file.get(&qualified) {
        resolved.push(target_rel);
      } else if !base_mod.is_empty()
        && let Some(&target_rel) = module_to_file.get(&base_mod)
      {
        resolved.push(target_rel);
      }
    }
  }
  resolved
}

fn resolve_python_from_base(rel: &str, raw_mod: &str) -> Option<String> {
  if !raw_mod.starts_with('.') {
    return Some(raw_mod.to_owned());
  }
  let dots = raw_mod.chars().take_while(|&ch| ch == '.').count();
  let suffix = raw_mod[dots..].trim();
  let parent_dir =
    Path::new(rel).parent().map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
  let mut stack: Vec<&str> = parent_dir.split('/').filter(|seg| !seg.is_empty()).collect();
  for _ in 1..dots {
    stack.pop()?;
  }
  let prefix = stack.join(".");
  match (prefix.is_empty(), suffix.is_empty()) {
    (true, true) => Some(String::new()),
    (true, false) => Some(suffix.to_owned()),
    (false, true) => Some(prefix),
    (false, false) => Some(format!("{prefix}.{suffix}")),
  }
}

fn check_project_portability(vfs: &RepoVfs, cfg: &RepoLintConfig, diags: &mut Vec<Diagnostic>) {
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
  cfg: &RepoLintConfig,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) {
  if cfg.portable_roots.is_empty()
    || !cfg.portable_roots.iter().any(|pat| glob_matches(pat, rel))
    || cfg.project.portable_exempt_paths.iter().any(|pat| glob_matches(pat, rel))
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
