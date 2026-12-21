//! Manifest staleness and unfulfilled-exemption gates for `project.toml` and `tarski.toml`.

mod scope;

use std::collections::{BTreeMap, BTreeSet};

use self::scope::{CargoIndex, DiagSite, EmptyDirPolicy, ManifestCtx, StaleRule};
use super::target_dag::file_contains_banned_project_identifier;
use super::test_layout::{find_leaked_ts_test, matches_ts_glob};
use crate::config::{
  DEFAULT_CONFIG_NAME,
  TarskiConfig,
  glob_matches,
  line_number_at_offset,
  resolve_posix_join,
};
use crate::diagnostics::{ByteSpan, Diagnostic, LintError, normalize_rel_path};
use crate::toml_scan::scan_toml_sections_detailed;
use crate::vfs::RepoVfs;

const KNIP_CONFIG_NAME: &str = "knip.json";

pub(super) fn check_manifest_freshness(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !cfg.general.project_manifest_path.is_empty()
    && file_set.contains(cfg.general.project_manifest_path.as_str())
  {
    check_project_manifest(vfs, cfg, file_set, &cfg.general.project_manifest_path, diags)?;
  }
  if file_set.contains(DEFAULT_CONFIG_NAME) {
    check_tarski_manifest(vfs, cfg, file_set, DEFAULT_CONFIG_NAME, diags)?;
  }
  if file_set.contains(KNIP_CONFIG_NAME) {
    check_knip_manifest(vfs, cfg, file_set, KNIP_CONFIG_NAME, diags)?;
  }
  Ok(())
}

pub(super) fn check_manifest_freshness_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  if !cfg.general.project_manifest_path.is_empty() && rel == cfg.general.project_manifest_path {
    check_project_manifest(vfs, cfg, file_set, rel, diags)?;
  }
  if rel == DEFAULT_CONFIG_NAME {
    check_tarski_manifest(vfs, cfg, file_set, rel, diags)?;
  }
  if rel == KNIP_CONFIG_NAME {
    check_knip_manifest(vfs, cfg, file_set, rel, diags)?;
  }
  Ok(())
}

fn check_project_manifest(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  manifest_rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(manifest_rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: manifest_rel.to_owned(), message: err.to_string() })?;
  let ctx = ManifestCtx::new(vfs, cfg, file_set, manifest_rel, raw);
  let cargo = if project_needs_cargo_index(&parsed) {
    CargoIndex::build(vfs, cfg)?
  } else {
    CargoIndex::default()
  };

  check_project_section(&ctx, &parsed, diags);
  check_topology_section(&ctx, &parsed, &cargo, diags)?;
  check_targets_and_contracts(&ctx, &parsed, &cargo, diags);
  check_launcher_and_wasm(&ctx, &parsed, &cargo, diags);
  check_release_sections(&ctx, &parsed, &cargo, diags);
  check_review_sections(&ctx, &parsed, diags);
  Ok(())
}

fn check_tarski_manifest(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  manifest_rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(manifest_rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: manifest_rel.to_owned(), message: err.to_string() })?;
  let ctx = ManifestCtx::new(vfs, cfg, file_set, manifest_rel, raw);

  if let Some(tbl) = parsed.get("general").and_then(toml::Value::as_table) {
    ctx
      .scope(tbl, ctx.section_body_range("general"), "[general]")
      .check_file_scalar("project_manifest_path", diags);
  }
  if let Some(tbl) = parsed.get("framework_topology").and_then(toml::Value::as_table) {
    let scope =
      ctx.scope(tbl, ctx.section_body_range("framework_topology"), "[framework_topology]");
    scope.check_shell_entrypoints(diags)?;
    scope.check_suppression_paths(diags)?;
    scope.check_dir_array("checked_dir_roots", EmptyDirPolicy::AllowEmptyDir, diags);
    scope.check_dir_array("peer_family_dirs", EmptyDirPolicy::RequireTrackedFile, diags);
    scope.check_glob_array("portable_roots", diags);
  }
  if let Some(tbl) = parsed.get("proofs").and_then(toml::Value::as_table) {
    ctx.scope(tbl, ctx.section_body_range("proofs"), "[proofs]").check_dir_scalar("dir", diags);
  }
  if let Some(arr) = parsed.get("thresholds").and_then(toml::Value::as_array) {
    for (idx, item) in arr.iter().enumerate() {
      if let Some(tbl) = item.as_table() {
        ctx
          .scope(tbl, ctx.array_block_range("thresholds", idx), "[[thresholds]]")
          .check_file_scalar("file", diags);
      }
    }
  }
  Ok(())
}

fn check_project_section(ctx: &ManifestCtx<'_>, parsed: &toml::Value, diags: &mut Vec<Diagnostic>) {
  let Some(tbl) = parsed.get("project").and_then(toml::Value::as_table) else {
    return;
  };
  let scope = ctx.scope(tbl, ctx.section_body_range("project"), "[project]");
  let banned_lower: Vec<String> = ctx
    .cfg
    .project
    .banned_project_identifiers
    .iter()
    .filter(|ident| !ident.is_empty())
    .map(|ident| ident.to_ascii_lowercase())
    .collect();

  for entry in scope.string_array("portable_exempt_paths") {
    let norm = normalize_rel_path(entry.value);
    let matched: Vec<&str> =
      ctx.vfs.files().iter().map(String::as_str).filter(|rel| glob_matches(&norm, rel)).collect();
    if matched.is_empty() {
      scope.push_stale(&entry, "portable_exempt_paths", "matches zero repository files", diags);
      continue;
    }
    let in_portable: Vec<&str> = matched
      .into_iter()
      .filter(|rel| ctx.cfg.portable_roots.iter().any(|root| glob_matches(root, rel)))
      .collect();
    if in_portable.is_empty() {
      scope.push_stale_rule(
        &entry,
        StaleRule::PortableExemption,
        ("portable_exempt_paths", "matches no files inside `portable_roots`"),
        diags,
      );
    } else if banned_lower.is_empty()
      || !in_portable
        .iter()
        .any(|rel| file_contains_banned_project_identifier(ctx.vfs, rel, &banned_lower))
    {
      scope.push_stale_rule(
        &entry,
        StaleRule::PortableExemption,
        ("portable_exempt_paths", "matches no file containing any banned project identifier"),
        diags,
      );
    }
  }
}

fn check_topology_section(
  ctx: &ManifestCtx<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let Some(tbl) = parsed.get("topology").and_then(toml::Value::as_table) else {
    return Ok(());
  };
  let scope = ctx.scope(tbl, ctx.section_body_range("topology"), "[topology]");
  scope.check_shell_entrypoints(diags)?;
  scope.check_suppression_paths(diags)?;
  scope.check_dir_array("checked_dir_roots", EmptyDirPolicy::AllowEmptyDir, diags);
  scope.check_dir_array("peer_family_dirs", EmptyDirPolicy::RequireTrackedFile, diags);
  scope.check_file_array("production_tsconfigs", diags);
  scope.check_file_array("zero_dep_npm_packages", diags);

  for entry in scope.string_array("host_packages") {
    let cargo_rel = format!("{}/Cargo.toml", normalize_rel_path(entry.value).trim_end_matches('/'));
    if !ctx.file_set.contains(cargo_rel.as_str()) {
      scope.push_stale(&entry, "host_packages", &format!("has no `{cargo_rel}` manifest"), diags);
    }
  }
  if let Some(deps_tbl) = tbl.get("s1_crate_allowed_deps").and_then(toml::Value::as_table) {
    check_s1_allowed_deps_freshness(ctx, deps_tbl, cargo, diags);
  }
  Ok(())
}

fn check_s1_allowed_deps_freshness(
  ctx: &ManifestCtx<'_>,
  deps_tbl: &toml::map::Map<String, toml::Value>,
  cargo: &CargoIndex,
  diags: &mut Vec<Diagnostic>,
) {
  let detailed = scan_toml_sections_detailed(ctx.raw, &ctx.lines);
  let key_lookup: BTreeMap<&str, (usize, usize, ByteSpan)> =
    detailed.get("topology.s1_crate_allowed_deps").map_or_else(BTreeMap::new, |(_, entries)| {
      entries
        .iter()
        .map(|entry| (entry.key.as_str(), (entry.start_line, entry.end_line, entry.key_span)))
        .collect()
    });
  let sec_range = ctx.section_body_range("topology.s1_crate_allowed_deps");

  for (crate_name, val) in deps_tbl {
    let key_info = key_lookup.get(crate_name.as_str()).copied();
    let Some(used_deps) = cargo.s1_crate_deps.get(crate_name.as_str()) else {
      let site = key_info.map_or(DiagSite { line: 1, span: None }, |(line, _, sp)| DiagSite {
        line,
        span: Some(sp),
      });
      ctx.push_diag(
        site,
        StaleRule::S1AllowedDep,
        format!(
          "Stale `[topology.s1_crate_allowed_deps]` crate '{crate_name}' does not match any S1 Cargo crate; remove it from `{}`.",
          ctx.manifest_rel
        ),
        diags,
      );
      continue;
    };
    let Some(arr) = val.as_array() else {
      continue;
    };
    let entry_range = key_info.map(|(s, e, _)| (s, e)).or(sec_range);
    for entry in ctx.string_entries_in_range(arr, entry_range, crate_name) {
      if !cargo.s1_crate_deps.contains_key(entry.value) && !used_deps.contains(entry.value) {
        ctx.push_diag(
          entry.site,
          StaleRule::S1AllowedDep,
          format!(
            "Stale `[topology.s1_crate_allowed_deps].{crate_name}` dependency '{}' is not declared in '{crate_name}' Cargo.toml; remove it from `{}`.",
            entry.value, ctx.manifest_rel
          ),
          diags,
        );
      }
    }
  }
}

fn check_targets_and_contracts(
  ctx: &ManifestCtx<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diags: &mut Vec<Diagnostic>,
) {
  if let Some(targets) = parsed.get("targets").and_then(toml::Value::as_array) {
    for (idx, item) in targets.iter().enumerate() {
      if let Some(tbl) = item.as_table() {
        let id = tbl.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let owner = format!("[[targets]] ({id})");
        let scope = ctx.scope(tbl, ctx.array_block_range("targets", idx), &owner);
        scope.check_positive_and_exclude(("paths", "exclude_paths"), diags);
        scope.check_target_cargo_package(cargo, diags);
      }
    }
  }
  if let Some(contracts) = parsed.get("contracts").and_then(toml::Value::as_array) {
    for (idx, item) in contracts.iter().enumerate() {
      if let Some(tbl) = item.as_table() {
        let scope = ctx.scope(tbl, ctx.array_block_range("contracts", idx), "[[contracts]]");
        scope.check_file_array("sources", diags);
        scope.check_file_scalar("output", diags);
      }
    }
  }
}

fn check_launcher_and_wasm(
  ctx: &ManifestCtx<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diags: &mut Vec<Diagnostic>,
) {
  if let Some(tbl) = parsed.get("launcher").and_then(toml::Value::as_table) {
    let scope = ctx.scope(tbl, ctx.section_body_range("launcher"), "[launcher]");
    scope.check_dir_scalar("frontend_dir", diags);
    scope.check_dir_scalar("page_dir", diags);
    scope.check_cargo_scalar("backend_bin", &cargo.bins, diags);
  }
  if let Some(tbl) = parsed.get("wasm").and_then(toml::Value::as_table) {
    ctx.scope(tbl, ctx.section_body_range("wasm"), "[wasm]").check_cargo_scalar(
      "package",
      &cargo.packages,
      diags,
    );
  }
}

fn check_release_sections(
  ctx: &ManifestCtx<'_>,
  parsed: &toml::Value,
  cargo: &CargoIndex,
  diags: &mut Vec<Diagnostic>,
) {
  let Some(release) = parsed.get("release").and_then(toml::Value::as_table) else {
    return;
  };
  let valid_targets: BTreeSet<&str> = ctx.cfg.targets.iter().map(|t| t.id.as_str()).collect();
  let rel_scope = ctx.scope(release, ctx.section_body_range("release"), "[release]");
  rel_scope.check_cargo_scalar("binary_name", &cargo.bins, diags);
  rel_scope.check_glob_array("trigger_paths", diags);
  rel_scope.check_target_refs(&valid_targets, diags);

  if let Some(pages) = release.get("pages").and_then(toml::Value::as_table) {
    let pages_scope = ctx.scope(pages, ctx.section_body_range("release.pages"), "[release.pages]");
    pages_scope.check_file_scalar("manifest_path", diags);
    pages_scope.check_glob_array("trigger_paths", diags);
    pages_scope.check_target_refs(&valid_targets, diags);
  }
  if let Some(subs) = release.get("subprojects").and_then(toml::Value::as_array) {
    for (idx, item) in subs.iter().enumerate() {
      if let Some(tbl) = item.as_table() {
        let id = tbl.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let owner = format!("[[release.subprojects]] ({id})");
        let scope = ctx.scope(tbl, ctx.array_block_range("release.subprojects", idx), &owner);
        scope.check_file_scalar("manifest_path", diags);
        scope.check_glob_array("trigger_paths", diags);
        scope.check_target_refs(&valid_targets, diags);
      }
    }
  }
}

fn check_review_sections(ctx: &ManifestCtx<'_>, parsed: &toml::Value, diags: &mut Vec<Diagnostic>) {
  let Some(review) = parsed.get("review").and_then(toml::Value::as_table) else {
    return;
  };
  let scope = ctx.scope(review, ctx.section_body_range("review"), "[review]");
  scope.check_file_scalar("overlay_path", diags);
  scope.check_dir_array("constant_buckets", EmptyDirPolicy::RequireTrackedFile, diags);
  scope.check_dir_array("peer_constant_dirs", EmptyDirPolicy::RequireTrackedFile, diags);
  scope.check_dir_array("reading_sub_paths", EmptyDirPolicy::RequireTrackedFile, diags);
  scope.check_glob_array("structural_triggers", diags);

  if let Some(roadmaps) = review.get("roadmaps").and_then(toml::Value::as_array) {
    for (idx, item) in roadmaps.iter().enumerate() {
      if let Some(tbl) = item.as_table() {
        ctx
          .scope(tbl, ctx.array_block_range("review.roadmaps", idx), "[[review.roadmaps]]")
          .check_file_scalar("path", diags);
      }
    }
  }
  if let Some(specs) = review.get("specialists").and_then(toml::Value::as_array) {
    let mut owner_by_file: BTreeMap<&str, &str> = BTreeMap::new();
    for (idx, item) in specs.iter().enumerate() {
      if let Some(tbl) = item.as_table() {
        let id = tbl.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let owner = format!("[[review.specialists]] ({id})");
        let spec_scope = ctx.scope(tbl, ctx.array_block_range("review.specialists", idx), &owner);
        let matched =
          spec_scope.check_positive_and_exclude(("patterns", "exclude_patterns"), diags);
        let mut overlaps: BTreeMap<&str, &str> = BTreeMap::new();
        for rel in matched {
          if let Some(&prior_id) = owner_by_file.get(rel) {
            overlaps.entry(prior_id).or_insert(rel);
          } else {
            owner_by_file.insert(rel, id);
          }
        }
        let id_site = spec_scope.scalar_site("id");
        for (prior_id, sample_file) in overlaps {
          ctx.push_diag(
            id_site,
            StaleRule::ReviewSpecialistOverlap,
            format!(
              "Overlapping `[[review.specialists]]` rules: '{id}' overlaps '{prior_id}' on '{sample_file}'; keep specialist path rules strictly disjoint."
            ),
            diags,
          );
        }
      }
    }
  }
}

fn check_knip_manifest(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  file_set: &BTreeSet<&str>,
  knip_rel: &str,
  diags: &mut Vec<Diagnostic>,
) -> Result<(), LintError> {
  let raw = vfs.read_utf8(knip_rel)?;
  let parsed: serde_json::Value = serde_json::from_str(raw)
    .map_err(|err| LintError::Parse { path: knip_rel.to_owned(), message: err.to_string() })?;
  let entries = collect_knip_entries(&parsed);
  let has_prod_entry =
    entries.iter().any(|(_, entry)| !entry.starts_with('!') && entry.ends_with('!'));
  if has_prod_entry
    && parsed.get("ignoreExportsUsedInFile").and_then(serde_json::Value::as_bool) != Some(true)
  {
    let span = find_json_string_span(raw, None, "ignoreExportsUsedInFile");
    let line = span.map_or(1, |sp| line_number_at_offset(raw, sp.start()));
    let mut diag = Diagnostic::error(
      knip_rel,
      line,
      StaleRule::KnipContractParity.as_str(),
      format!(
        "Knip config `{knip_rel}` declares production `!` entries without `\"ignoreExportsUsedInFile\": true`."
      ),
    );
    if let Some(sp) = span {
      diag = diag.with_span(sp);
    }
    diags.push(diag);
  }

  let contract_outputs: BTreeSet<String> =
    cfg.contracts.iter().map(|c| normalize_rel_path(&c.output)).collect();
  let manifest_label = if cfg.general.project_manifest_path.is_empty() {
    "project.toml"
  } else {
    cfg.general.project_manifest_path.as_str()
  };

  for (ws_key, raw_entry) in entries {
    if raw_entry.starts_with('!') {
      continue;
    }
    let clean = raw_entry.trim_end_matches('!');
    if !clean.ends_with("_api.ts") || clean.contains(['*', '?']) {
      continue;
    }
    let ws_base = ws_key.map_or_else(String::new, normalize_rel_path);
    let resolved = resolve_posix_join(&ws_base, &normalize_rel_path(clean));
    if !contract_outputs.contains(&resolved) {
      let span = find_json_string_span(raw, ws_key, raw_entry);
      let line = span.map_or(1, |sp| line_number_at_offset(raw, sp.start()));
      let mut diag = Diagnostic::error(
        knip_rel,
        line,
        StaleRule::KnipContractParity.as_str(),
        format!(
          "Knip entry '{raw_entry}' resolves to '{resolved}', which is not a generated `[[contracts]].output` in `{manifest_label}`; remove the stale `*_api.ts` entry or register its contract."
        ),
      );
      if let Some(sp) = span {
        diag = diag.with_span(sp);
      }
      diags.push(diag);
    }
  }
  check_knip_prod_test_exclusions((knip_rel, raw), &parsed, file_set, diags);
  Ok(())
}

fn collect_knip_entries(parsed: &serde_json::Value) -> Vec<(Option<&str>, &str)> {
  let mut out = Vec::new();
  for entry in collect_knip_string_list(parsed.get("entry")) {
    out.push((None, entry));
  }
  if let Some(workspaces) = parsed.get("workspaces").and_then(serde_json::Value::as_object) {
    for (ws_dir, ws_val) in workspaces {
      for entry in collect_knip_string_list(ws_val.get("entry")) {
        out.push((Some(ws_dir.as_str()), entry));
      }
    }
  }
  out
}

fn check_knip_prod_test_exclusions(
  knip_file: (&str, &str),
  parsed: &serde_json::Value,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) {
  check_knip_workspace_prod_exclusions(knip_file, None, parsed, file_set, diags);
  if let Some(workspaces) = parsed.get("workspaces").and_then(serde_json::Value::as_object) {
    for (ws_dir, ws_val) in workspaces {
      check_knip_workspace_prod_exclusions(
        knip_file,
        Some(ws_dir.as_str()),
        ws_val,
        file_set,
        diags,
      );
    }
  }
}

fn check_knip_workspace_prod_exclusions(
  knip_file: (&str, &str),
  ws_key: Option<&str>,
  scope_obj: &serde_json::Value,
  file_set: &BTreeSet<&str>,
  diags: &mut Vec<Diagnostic>,
) {
  let projects = collect_knip_string_list(scope_obj.get("project"));
  let prod_includes: Vec<(&str, &str)> = projects
    .iter()
    .copied()
    .filter(|pat| !pat.starts_with('!') && pat.ends_with('!'))
    .map(|raw_pat| (raw_pat, raw_pat.trim_end_matches('!')))
    .collect();
  if prod_includes.is_empty() {
    return;
  }

  let prod_excludes = collect_knip_prod_excludes(&projects);
  let owner_prefix = ws_key.map_or_else(String::new, |ws| {
    let norm = normalize_rel_path(ws);
    let trimmed = norm.trim_matches('/');
    if trimmed.is_empty() || trimmed == "." { String::new() } else { format!("{trimmed}/") }
  });
  let include_pats: Vec<&str> = prod_includes.iter().map(|&(_, clean)| clean).collect();
  let Some(leaked) = find_leaked_ts_test(file_set, &owner_prefix, &include_pats, &prod_excludes)
  else {
    return;
  };
  let (knip_rel, raw) = knip_file;
  let offending_raw = prod_includes
    .iter()
    .find(|&&(_, clean)| matches_ts_glob(clean, &leaked))
    .map_or(prod_includes[0].0, |&(raw_pat, _)| raw_pat);
  let span = find_json_string_span(raw, ws_key, offending_raw);
  let line = span.map_or(1, |sp| line_number_at_offset(raw, sp.start()));
  let ws_label = ws_key.unwrap_or("<root>");
  let mut diag = Diagnostic::error(
    knip_rel,
    line,
    "prod-test-exclusion",
    format!(
      "Knip workspace '{ws_label}' production `project` glob '{offending_raw}' does not exclude test module '{leaked}'."
    ),
  );
  if let Some(sp) = span {
    diag = diag.with_span(sp);
  }
  diags.push(diag);
}

fn collect_knip_prod_excludes<'a>(projects: &[&'a str]) -> Vec<&'a str> {
  projects.iter().filter_map(|&pat| pat.strip_prefix('!')?.strip_suffix('!')).collect()
}

fn collect_knip_string_list(val: Option<&serde_json::Value>) -> Vec<&str> {
  match val {
    Some(serde_json::Value::String(single)) => vec![single.as_str()],
    Some(serde_json::Value::Array(arr)) => {
      arr.iter().filter_map(serde_json::Value::as_str).collect()
    }
    _ => Vec::new(),
  }
}

fn find_json_string_span(raw: &str, ws_key: Option<&str>, literal: &str) -> Option<ByteSpan> {
  let quoted = serde_json::to_string(literal).ok()?;
  let search_start = ws_key
    .and_then(|ws| serde_json::to_string(ws).ok())
    .and_then(|ws_q| raw.find(&ws_q))
    .unwrap_or(0);
  let abs_start = if let Some(rel_off) = raw[search_start..].find(&quoted) {
    search_start + rel_off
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
      .is_some_and(|arr| arr.iter().any(|item| item.get("cargo_package").is_some()))
}

#[cfg(test)]
#[path = "manifest_freshness_test.rs"]
mod tests;
