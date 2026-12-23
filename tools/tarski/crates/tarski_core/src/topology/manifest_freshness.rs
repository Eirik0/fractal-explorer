//! Manifest staleness and unfulfilled-exemption gates for `project.toml` and `tarski.toml`.

mod scope;

use std::collections::{BTreeMap, BTreeSet};

use self::scope::{CargoIndex, DiagnosticSite, EmptyDirPolicy, ManifestContext, StaleRule};
use super::target_dag::file_contains_banned_project_identifier;
use super::test_layout::{find_leaked_ts_test, matches_ts_glob};
use crate::config::{
  DEFAULT_CONFIG_NAME,
  TarskiConfig,
  glob_matches,
  line_number_at_offset,
  resolve_posix_join,
};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError, normalize_relative_path};
use crate::rules::RULE_PROD_TEST_EXCLUSION;
use crate::toml_scan::scan_toml_sections_detailed;
use crate::vfs::RepoVfs;

pub(super) const KNIP_CONFIG_NAME: &str = "knip.json";

pub(super) fn check_manifest_freshness(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let project_path = &config.general.project_manifest_path;
  if vfs.is_file(project_path) {
    check_project_manifest(vfs, config, project_path, diagnostics)?;
  }
  if let Some(path) = vfs.find_file(DEFAULT_CONFIG_NAME) {
    check_tarski_manifest(vfs, config, path, diagnostics)?;
  }
  if let Some(path) = vfs.find_file(KNIP_CONFIG_NAME) {
    check_knip_manifest(vfs, config, path, diagnostics)?;
  }
  Ok(())
}

pub(super) fn check_manifest_freshness_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  if path == &config.general.project_manifest_path {
    check_project_manifest(vfs, config, path, diagnostics)?;
  }
  if path.as_str() == DEFAULT_CONFIG_NAME {
    check_tarski_manifest(vfs, config, path, diagnostics)?;
  }
  if path.as_str() == KNIP_CONFIG_NAME {
    check_knip_manifest(vfs, config, path, diagnostics)?;
  }
  Ok(())
}

fn check_project_manifest(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  manifest_path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let raw = vfs.read_utf8(manifest_path)?;
  let parsed: toml::Value = toml::from_str(raw).map_err(|error| TarskiError::Parse {
    path: manifest_path.clone(),
    message: error.to_string(),
  })?;
  let context = ManifestContext::new(vfs, config, manifest_path, raw);
  let cargo = if project_needs_cargo_index(&parsed) {
    CargoIndex::build(vfs, config)?
  } else {
    CargoIndex::default()
  };

  check_project_section(&context, &parsed, diagnostics);
  check_naming_scoped_section(&context, &parsed, diagnostics);
  check_topology_section(&context, &parsed, &cargo, diagnostics)?;
  check_targets_and_contracts(&context, &parsed, &cargo, diagnostics);
  check_launcher_and_wasm(&context, &parsed, &cargo, diagnostics);
  check_release_sections(&context, &parsed, &cargo, diagnostics);
  check_review_sections(&context, &parsed, diagnostics);
  Ok(())
}

fn check_tarski_manifest(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  manifest_path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let raw = vfs.read_utf8(manifest_path)?;
  let parsed: toml::Value = toml::from_str(raw).map_err(|error| TarskiError::Parse {
    path: manifest_path.clone(),
    message: error.to_string(),
  })?;
  let context = ManifestContext::new(vfs, config, manifest_path, raw);

  if let Some(table) = parsed.get("general").and_then(toml::Value::as_table) {
    context
      .scope(table, context.section_body_range("general"), "[general]")
      .check_file_scalar("project_manifest_path", diagnostics);
  }
  if let Some(table) = parsed.get("framework_topology").and_then(toml::Value::as_table) {
    let scope = context.scope(
      table,
      context.section_body_range("framework_topology"),
      "[framework_topology]",
    );
    scope.check_shell_entrypoints(diagnostics)?;
    scope.check_suppression_paths(diagnostics)?;
    scope.check_dir_array("checked_dir_roots", EmptyDirPolicy::AllowEmptyDir, diagnostics);
    scope.check_dir_array("peer_family_dirs", EmptyDirPolicy::RequireTrackedFile, diagnostics);
    scope.check_glob_array("portable_roots", diagnostics);
  }
  if let Some(table) = parsed.get("proofs").and_then(toml::Value::as_table) {
    context
      .scope(table, context.section_body_range("proofs"), "[proofs]")
      .check_dir_scalar("dir", diagnostics);
  }
  if let Some(array) = parsed.get("thresholds").and_then(toml::Value::as_array) {
    for (i, item) in array.iter().enumerate() {
      if let Some(table) = item.as_table() {
        context
          .scope(table, context.array_block_range("thresholds", i), "[[thresholds]]")
          .check_file_scalar("file", diagnostics);
      }
    }
  }
  Ok(())
}

fn check_project_section(
  context: &ManifestContext<'_>,
  parsed: &toml::Value,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(table) = parsed.get("project").and_then(toml::Value::as_table) else {
    return;
  };
  let scope = context.scope(table, context.section_body_range("project"), "[project]");
  let banned_lower: Vec<String> = context
    .config
    .project
    .banned_project_identifiers
    .iter()
    .filter(|identifier| !identifier.is_empty())
    .map(|identifier| identifier.to_ascii_lowercase())
    .collect();

  for entry in scope.string_array("portable_exempt_paths") {
    let norm = normalize_relative_path(entry.value);
    let matched: Vec<&RepoPath> =
      context.vfs.files().iter().filter(|path| glob_matches(&norm, path.as_str())).collect();
    if matched.is_empty() {
      scope.push_stale(
        &entry,
        "portable_exempt_paths",
        "matches zero repository files",
        diagnostics,
      );
      continue;
    }
    let in_portable: Vec<&RepoPath> = matched
      .into_iter()
      .filter(|path| {
        context.config.portable_roots.iter().any(|root| glob_matches(root, path.as_str()))
      })
      .collect();
    if in_portable.is_empty() {
      scope.push_stale_rule(
        &entry,
        StaleRule::PortableExemption,
        ("portable_exempt_paths", "matches no files inside `portable_roots`"),
        diagnostics,
      );
    } else if banned_lower.is_empty()
      || !in_portable
        .iter()
        .any(|path| file_contains_banned_project_identifier(context.vfs, path, &banned_lower))
    {
      scope.push_stale_rule(
        &entry,
        StaleRule::PortableExemption,
        ("portable_exempt_paths", "matches no file containing any banned project identifier"),
        diagnostics,
      );
    }
  }
}

fn check_naming_scoped_section(
  context: &ManifestContext<'_>,
  parsed: &toml::Value,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(scoped) =
    parsed.get("naming").and_then(|table| table.get("scoped")).and_then(toml::Value::as_array)
  else {
    return;
  };
  for (i, item) in scoped.iter().enumerate() {
    if let Some(table) = item.as_table() {
      let owner = format!("[[naming.scoped]] ({i})");
      let scope = context.scope(table, context.array_block_range("naming.scoped", i), &owner);
      scope.check_positive_and_exclude(("paths", "exclude_paths"), diagnostics);
    }
  }
}

fn check_topology_section(
  context: &ManifestContext<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let Some(table) = parsed.get("topology").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let scope = context.scope(table, context.section_body_range("topology"), "[topology]");
  scope.check_shell_entrypoints(diagnostics)?;
  scope.check_suppression_paths(diagnostics)?;
  scope.check_dir_array("checked_dir_roots", EmptyDirPolicy::AllowEmptyDir, diagnostics);
  scope.check_dir_array("peer_family_dirs", EmptyDirPolicy::RequireTrackedFile, diagnostics);
  scope.check_file_array("production_tsconfigs", diagnostics);
  scope.check_file_array("zero_dep_npm_packages", diagnostics);

  for entry in scope.string_array("host_packages") {
    let cargo_path =
      format!("{}/Cargo.toml", normalize_relative_path(entry.value).trim_end_matches('/'));
    if context.vfs.find_file(&cargo_path).is_none() {
      scope.push_stale(
        &entry,
        "host_packages",
        &format!("has no `{cargo_path}` manifest"),
        diagnostics,
      );
    }
  }
  if let Some(deps_table) = table.get("s1_crate_allowed_deps").and_then(toml::Value::as_table) {
    check_s1_allowed_deps_freshness(context, deps_table, cargo, diagnostics);
  }
  Ok(())
}

fn check_s1_allowed_deps_freshness(
  context: &ManifestContext<'_>,
  deps_table: &toml::map::Map<String, toml::Value>,
  cargo: &CargoIndex,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let detailed = scan_toml_sections_detailed(context.raw, &context.lines);
  let key_lookup: BTreeMap<&str, (usize, usize, ByteSpan)> =
    detailed.get("topology.s1_crate_allowed_deps").map_or_else(BTreeMap::new, |(_, entries)| {
      entries
        .iter()
        .map(|entry| (entry.key.as_str(), (entry.start_line, entry.end_line, entry.key_span)))
        .collect()
    });
  let section_range = context.section_body_range("topology.s1_crate_allowed_deps");

  for (crate_name, value) in deps_table {
    let key_info = key_lookup.get(crate_name.as_str()).copied();
    let Some(used_deps) = cargo.s1_crate_deps.get(crate_name.as_str()) else {
      let site = key_info.map_or(DiagnosticSite { line: 1, span: None }, |(line, _, span)| {
        DiagnosticSite { line, span: Some(span) }
      });
      context.push_diagnostic(
        site,
        StaleRule::S1AllowedDep,
        format!(
          "Stale `[topology.s1_crate_allowed_deps]` crate '{crate_name}' does not match any S1 Cargo crate; remove it from `{}`.",
          context.manifest_path
        ),
        diagnostics,
      );
      continue;
    };
    let Some(array) = value.as_array() else {
      continue;
    };
    let entry_range = key_info.map(|(s, e, _)| (s, e)).or(section_range);
    for entry in context.string_entries_in_range(array, entry_range, crate_name) {
      if !cargo.s1_crate_deps.contains_key(entry.value) && !used_deps.contains(entry.value) {
        context.push_diagnostic(
          entry.site,
          StaleRule::S1AllowedDep,
          format!(
            "Stale `[topology.s1_crate_allowed_deps].{crate_name}` dependency '{}' is not declared in '{crate_name}' Cargo.toml; remove it from `{}`.",
            entry.value, context.manifest_path
          ),
          diagnostics,
        );
      }
    }
  }
}

fn check_targets_and_contracts(
  context: &ManifestContext<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if let Some(targets) = parsed.get("targets").and_then(toml::Value::as_array) {
    for (i, item) in targets.iter().enumerate() {
      if let Some(table) = item.as_table() {
        let id = table.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let owner = format!("[[targets]] ({id})");
        let scope = context.scope(table, context.array_block_range("targets", i), &owner);
        scope.check_positive_and_exclude(("paths", "exclude_paths"), diagnostics);
        scope.check_target_cargo_package(cargo, diagnostics);
      }
    }
  }
  if let Some(contracts) = parsed.get("contracts").and_then(toml::Value::as_array) {
    for (i, item) in contracts.iter().enumerate() {
      if let Some(table) = item.as_table() {
        let scope =
          context.scope(table, context.array_block_range("contracts", i), "[[contracts]]");
        scope.check_file_array("sources", diagnostics);
        scope.check_file_scalar("output", diagnostics);
        scope.check_manifest_constants(parsed, i, diagnostics);
      }
    }
  }
}

fn check_launcher_and_wasm(
  context: &ManifestContext<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diagnostics: &mut Vec<Diagnostic>,
) {
  if let Some(table) = parsed.get("launcher").and_then(toml::Value::as_table) {
    let scope = context.scope(table, context.section_body_range("launcher"), "[launcher]");
    scope.check_dir_scalar("frontend_dir", diagnostics);
    scope.check_dir_scalar("page_dir", diagnostics);
    scope.check_cargo_scalar("backend_bin", &cargo.bins, diagnostics);
  }
  if let Some(table) = parsed.get("wasm").and_then(toml::Value::as_table) {
    context.scope(table, context.section_body_range("wasm"), "[wasm]").check_cargo_scalar(
      "package",
      &cargo.packages,
      diagnostics,
    );
  }
}

fn check_release_sections(
  context: &ManifestContext<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(release) = parsed.get("release").and_then(toml::Value::as_table) else {
    return;
  };
  let valid_targets: BTreeSet<&str> =
    context.config.targets.iter().map(|t| t.id.as_str()).collect();
  let release_scope = context.scope(release, context.section_body_range("release"), "[release]");
  release_scope.check_cargo_scalar("binary_name", &cargo.bins, diagnostics);
  release_scope.check_glob_array("trigger_paths", diagnostics);
  release_scope.check_target_refs(&valid_targets, diagnostics);

  if let Some(pages) = release.get("pages").and_then(toml::Value::as_table) {
    let pages_scope =
      context.scope(pages, context.section_body_range("release.pages"), "[release.pages]");
    pages_scope.check_file_scalar("manifest_path", diagnostics);
    pages_scope.check_glob_array("trigger_paths", diagnostics);
    pages_scope.check_target_refs(&valid_targets, diagnostics);
  }
  if let Some(subs) = release.get("subprojects").and_then(toml::Value::as_array) {
    for (i, item) in subs.iter().enumerate() {
      if let Some(table) = item.as_table() {
        let id = table.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let owner = format!("[[release.subprojects]] ({id})");
        let scope =
          context.scope(table, context.array_block_range("release.subprojects", i), &owner);
        scope.check_file_scalar("manifest_path", diagnostics);
        scope.check_glob_array("trigger_paths", diagnostics);
        scope.check_target_refs(&valid_targets, diagnostics);
      }
    }
  }
}

fn check_review_sections(
  context: &ManifestContext<'_>,
  parsed: &toml::Value,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let Some(review) = parsed.get("review").and_then(toml::Value::as_table) else {
    return;
  };
  let scope = context.scope(review, context.section_body_range("review"), "[review]");
  scope.check_file_scalar("overlay_path", diagnostics);
  scope.check_dir_array("constant_buckets", EmptyDirPolicy::RequireTrackedFile, diagnostics);
  scope.check_dir_array("peer_constant_dirs", EmptyDirPolicy::RequireTrackedFile, diagnostics);
  scope.check_dir_array("reading_sub_paths", EmptyDirPolicy::RequireTrackedFile, diagnostics);
  scope.check_glob_array("structural_triggers", diagnostics);

  if let Some(roadmaps) = review.get("roadmaps").and_then(toml::Value::as_array) {
    for (i, item) in roadmaps.iter().enumerate() {
      if let Some(table) = item.as_table() {
        context
          .scope(table, context.array_block_range("review.roadmaps", i), "[[review.roadmaps]]")
          .check_file_scalar("path", diagnostics);
      }
    }
  }
  if let Some(specs) = review.get("specialists").and_then(toml::Value::as_array) {
    let mut owner_by_file: BTreeMap<&str, &str> = BTreeMap::new();
    for (index, item) in specs.iter().enumerate() {
      if let Some(table) = item.as_table() {
        let id = table.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let owner = format!("[[review.specialists]] ({id})");
        let spec_scope =
          context.scope(table, context.array_block_range("review.specialists", index), &owner);
        let matched =
          spec_scope.check_positive_and_exclude(("patterns", "exclude_patterns"), diagnostics);
        let mut overlaps: BTreeMap<&str, &str> = BTreeMap::new();
        for file_path in matched {
          if let Some(&prior_id) = owner_by_file.get(file_path) {
            overlaps.entry(prior_id).or_insert(file_path);
          } else {
            owner_by_file.insert(file_path, id);
          }
        }
        let id_site = spec_scope.scalar_site("id");
        for (prior_id, sample_file) in overlaps {
          context.push_diagnostic(
            id_site,
            StaleRule::ReviewSpecialistOverlap,
            format!(
              "Overlapping `[[review.specialists]]` rules: '{id}' overlaps '{prior_id}' on '{sample_file}'; keep specialist path rules strictly disjoint."
            ),
            diagnostics,
          );
        }
      }
    }
  }
}

fn check_knip_manifest(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  knip_path: &RepoPath,
  diagnostics: &mut Vec<Diagnostic>,
) -> Result<(), TarskiError> {
  let raw = vfs.read_utf8(knip_path)?;
  let parsed: serde_json::Value = serde_json::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: knip_path.clone(), message: error.to_string() })?;
  let entries = collect_knip_entries(&parsed);
  let has_prod_entry =
    entries.iter().any(|(_, entry)| !entry.starts_with('!') && entry.ends_with('!'));
  if has_prod_entry
    && parsed.get("ignoreExportsUsedInFile").and_then(serde_json::Value::as_bool) != Some(true)
  {
    let span = find_json_string_span(raw, None, "ignoreExportsUsedInFile");
    let line = span.map_or(1, |byte_span| line_number_at_offset(raw, byte_span.start()));
    let mut diagnostic = Diagnostic::error(
      knip_path,
      line,
      StaleRule::KnipContractParity.as_str(),
      format!(
        "Knip config `{knip_path}` declares production `!` entries without `\"ignoreExportsUsedInFile\": true`."
      ),
    );
    if let Some(byte_span) = span {
      diagnostic = diagnostic.with_span(byte_span);
    }
    diagnostics.push(diagnostic);
  }

  let contract_outputs: BTreeSet<&str> =
    config.contracts.iter().map(|c| c.output.as_str()).collect();
  let manifest_label = &config.general.project_manifest_path;

  for (workspace_key, raw_entry) in entries {
    if raw_entry.starts_with('!') {
      continue;
    }
    let clean = raw_entry.trim_end_matches('!');
    if !clean.ends_with("_api.ts") || clean.contains(['*', '?']) {
      continue;
    }
    let workspace_base = workspace_key.map_or_else(String::new, normalize_relative_path);
    let resolved = resolve_posix_join(&workspace_base, &normalize_relative_path(clean));
    if !contract_outputs.contains(resolved.as_str()) {
      let span = find_json_string_span(raw, workspace_key, raw_entry);
      let line = span.map_or(1, |byte_span| line_number_at_offset(raw, byte_span.start()));
      let mut diagnostic = Diagnostic::error(
        knip_path,
        line,
        StaleRule::KnipContractParity.as_str(),
        format!(
          "Knip entry '{raw_entry}' resolves to '{resolved}', which is not a generated `[[contracts]].output` in `{manifest_label}`; remove the stale `*_api.ts` entry or register its contract."
        ),
      );
      if let Some(byte_span) = span {
        diagnostic = diagnostic.with_span(byte_span);
      }
      diagnostics.push(diagnostic);
    }
  }
  check_knip_prod_test_exclusions(vfs, (knip_path, raw), &parsed, diagnostics);
  Ok(())
}

fn collect_knip_entries(parsed: &serde_json::Value) -> Vec<(Option<&str>, &str)> {
  let mut out = Vec::new();
  for entry in collect_knip_string_list(parsed.get("entry")) {
    out.push((None, entry));
  }
  if let Some(workspaces) = parsed.get("workspaces").and_then(serde_json::Value::as_object) {
    for (workspace_dir, workspace_value) in workspaces {
      for entry in collect_knip_string_list(workspace_value.get("entry")) {
        out.push((Some(workspace_dir.as_str()), entry));
      }
    }
  }
  out
}

fn check_knip_prod_test_exclusions(
  vfs: &RepoVfs,
  knip_file: (&RepoPath, &str),
  parsed: &serde_json::Value,
  diagnostics: &mut Vec<Diagnostic>,
) {
  check_knip_workspace_prod_exclusions(vfs, knip_file, None, parsed, diagnostics);
  if let Some(workspaces) = parsed.get("workspaces").and_then(serde_json::Value::as_object) {
    for (workspace_dir, workspace_value) in workspaces {
      check_knip_workspace_prod_exclusions(
        vfs,
        knip_file,
        Some(workspace_dir.as_str()),
        workspace_value,
        diagnostics,
      );
    }
  }
}

fn check_knip_workspace_prod_exclusions(
  vfs: &RepoVfs,
  knip_file: (&RepoPath, &str),
  workspace_key: Option<&str>,
  scope_object: &serde_json::Value,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let projects = collect_knip_string_list(scope_object.get("project"));
  let prod_includes: Vec<(&str, &str)> = projects
    .iter()
    .copied()
    .filter(|pattern| !pattern.starts_with('!') && pattern.ends_with('!'))
    .map(|raw_pattern| (raw_pattern, raw_pattern.trim_end_matches('!')))
    .collect();
  if prod_includes.is_empty() {
    return;
  }

  let prod_excludes = collect_knip_prod_excludes(&projects);
  let owner_prefix = workspace_key.map_or_else(String::new, |workspace| {
    let norm = normalize_relative_path(workspace);
    let trimmed = norm.trim_matches('/');
    if trimmed.is_empty() || trimmed == "." { String::new() } else { format!("{trimmed}/") }
  });
  let include_patterns: Vec<&str> = prod_includes.iter().map(|&(_, clean)| clean).collect();
  let Some(leaked) = find_leaked_ts_test(vfs, &owner_prefix, &include_patterns, &prod_excludes)
  else {
    return;
  };
  let (knip_path, raw) = knip_file;
  let offending_raw = prod_includes
    .iter()
    .find(|&&(_, clean)| matches_ts_glob(clean, &leaked))
    .map_or(prod_includes[0].0, |&(raw_pattern, _)| raw_pattern);
  let span = find_json_string_span(raw, workspace_key, offending_raw);
  let line = span.map_or(1, |byte_span| line_number_at_offset(raw, byte_span.start()));
  let workspace_label = workspace_key.unwrap_or("<root>");
  let mut diagnostic = Diagnostic::error(
    knip_path,
    line,
    RULE_PROD_TEST_EXCLUSION,
    format!(
      "Knip workspace '{workspace_label}' production `project` glob '{offending_raw}' does not exclude test module '{leaked}'."
    ),
  );
  if let Some(byte_span) = span {
    diagnostic = diagnostic.with_span(byte_span);
  }
  diagnostics.push(diagnostic);
}

fn collect_knip_prod_excludes<'a>(projects: &[&'a str]) -> Vec<&'a str> {
  projects.iter().filter_map(|&pattern| pattern.strip_prefix('!')?.strip_suffix('!')).collect()
}

fn collect_knip_string_list(value: Option<&serde_json::Value>) -> Vec<&str> {
  match value {
    Some(serde_json::Value::String(single)) => vec![single.as_str()],
    Some(serde_json::Value::Array(array)) => {
      array.iter().filter_map(serde_json::Value::as_str).collect()
    }
    _ => Vec::new(),
  }
}

fn find_json_string_span(
  raw: &str,
  workspace_key: Option<&str>,
  literal: &str,
) -> Option<ByteSpan> {
  let quoted = serde_json::to_string(literal).ok()?;
  let search_start = workspace_key
    .and_then(|workspace| serde_json::to_string(workspace).ok())
    .and_then(|workspace_quoted| raw.find(&workspace_quoted))
    .unwrap_or(0);
  let abs_start = if let Some(relative_offset) = raw[search_start..].find(&quoted) {
    search_start + relative_offset
  } else {
    raw.find(&quoted)?
  };
  Some(ByteSpan::new(abs_start, abs_start + quoted.len()))
}

fn project_needs_cargo_index(parsed: &toml::Value) -> bool {
  parsed.get("topology").and_then(|t| t.get("s1_crate_allowed_deps")).is_some()
    || parsed.get("launcher").and_then(|l| l.get("backend_bin")).is_some()
    || parsed.get("release").and_then(|r| r.get("binary_name")).is_some()
    || parsed.get("wasm").and_then(|w| w.get("package")).is_some()
    || parsed
      .get("targets")
      .and_then(toml::Value::as_array)
      .is_some_and(|array| array.iter().any(|item| item.get("cargo_package").is_some()))
}

#[cfg(test)]
#[path = "manifest_freshness_test.rs"]
mod tests;
