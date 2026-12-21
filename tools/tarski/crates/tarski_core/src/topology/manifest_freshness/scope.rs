//! TOML span context, section-scoped freshness predicates, and Cargo crate/binary index.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::super::target_dag::collect_cargo_dep_tables;
use super::super::test_layout::stale_shell_entrypoint_reason;
use super::super::toml_scan::{
  ScannedArrayTables,
  find_toml_key_array_span,
  find_toml_key_string_span,
  scan_toml_array_string_tokens,
  scan_toml_single_section_ranges,
  scan_toml_table_array_blocks,
};
use crate::config::{
  Stratum,
  TarskiConfig,
  classify_stratum,
  glob_matches,
  has_ext,
  line_number_at_offset,
  resolve_posix_join,
};
use crate::diagnostics::{ByteSpan, Diagnostic, LintError, normalize_rel_path};
use crate::lang::{count_python_suppressions, ts_file_uses_allowed_suppression};
use crate::rules::comments::is_test_like_path;
use crate::rules::text_fix::LineIndex;
use crate::vfs::RepoVfs;

#[derive(Clone, Copy)]
pub(super) enum EmptyDirPolicy {
  RequireTrackedFile,
  AllowEmptyDir,
}

#[derive(Clone, Copy)]
pub(super) enum StaleRule {
  Path,
  ShellEntrypoint,
  S1AllowedDep,
  SuppressionExemption,
  PortableExemption,
  ReviewSpecialistOverlap,
  KnipContractParity,
}

impl StaleRule {
  pub(super) const fn as_str(self) -> &'static str {
    match self {
      Self::Path => "stale-manifest-path",
      Self::ShellEntrypoint => "stale-shell-entrypoint",
      Self::S1AllowedDep => "stale-s1-allowed-dep",
      Self::SuppressionExemption => "stale-suppression-exemption",
      Self::PortableExemption => "stale-portable-exemption",
      Self::ReviewSpecialistOverlap => "review-specialist-overlap",
      Self::KnipContractParity => "knip-contract-parity",
    }
  }
}

#[derive(Clone, Copy)]
pub(super) struct DiagSite {
  pub(super) line: usize,
  pub(super) span: Option<ByteSpan>,
}

pub(super) struct SpannedStr<'a> {
  pub(super) value: &'a str,
  pub(super) site: DiagSite,
}

pub(super) struct ManifestCtx<'a> {
  pub(super) vfs: &'a RepoVfs,
  pub(super) cfg: &'a TarskiConfig,
  pub(super) file_set: &'a BTreeSet<&'a str>,
  pub(super) manifest_rel: &'a str,
  pub(super) raw: &'a str,
  pub(super) lines: LineIndex,
  section_ranges: BTreeMap<String, (usize, usize)>,
  array_tables: ScannedArrayTables,
}

impl<'a> ManifestCtx<'a> {
  pub(super) fn new(
    vfs: &'a RepoVfs,
    cfg: &'a TarskiConfig,
    file_set: &'a BTreeSet<&'a str>,
    manifest_rel: &'a str,
    raw: &'a str,
  ) -> Self {
    let lines = LineIndex::new(raw);
    let section_ranges = scan_toml_single_section_ranges(raw, &lines);
    let array_tables = scan_toml_table_array_blocks(raw, &lines);
    Self { vfs, cfg, file_set, manifest_rel, raw, lines, section_ranges, array_tables }
  }

  pub(super) const fn scope<'b>(
    &'b self,
    tbl: &'b toml::map::Map<String, toml::Value>,
    range: Option<(usize, usize)>,
    owner: &'b str,
  ) -> SectionScope<'a, 'b> {
    SectionScope { ctx: self, tbl, range, owner }
  }

  pub(super) fn section_body_range(&self, section: &str) -> Option<(usize, usize)> {
    self.section_ranges.get(section).map(|&(start, end)| (start + 1, end))
  }

  pub(super) fn array_block_range(&self, table_name: &str, idx: usize) -> Option<(usize, usize)> {
    self
      .array_tables
      .by_name
      .get(table_name)
      .and_then(|blocks| blocks.get(idx))
      .map(|block| (block.header_line + 1, block.body_end_line))
  }

  pub(super) fn string_entries_in_range<'b>(
    &self,
    arr: &'b [toml::Value],
    range: Option<(usize, usize)>,
    key: &str,
  ) -> Vec<SpannedStr<'b>> {
    let tokens = range
      .and_then(|r| find_toml_key_array_span(self.raw, &self.lines, r, key))
      .map_or_else(Vec::new, |span| scan_toml_array_string_tokens(self.raw, span));
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
      if let Some(value) = item.as_str() {
        let span = (tokens.len() == arr.len()).then(|| tokens[idx]);
        let line = span.map_or(1, |sp| line_number_at_offset(self.raw, sp.start()));
        out.push(SpannedStr { value, site: DiagSite { line, span } });
      }
    }
    out
  }

  pub(super) fn scalar_string_in_range<'b>(
    &self,
    table: &'b toml::map::Map<String, toml::Value>,
    range: Option<(usize, usize)>,
    key: &str,
  ) -> Option<SpannedStr<'b>> {
    let value = table.get(key).and_then(toml::Value::as_str)?;
    if value.trim().is_empty() {
      return None;
    }
    let span = range.and_then(|r| find_toml_key_string_span(self.raw, &self.lines, r, key));
    let line = span.map_or(1, |sp| line_number_at_offset(self.raw, sp.start()));
    Some(SpannedStr { value, site: DiagSite { line, span } })
  }

  pub(super) fn push_diag(
    &self,
    site: DiagSite,
    rule: StaleRule,
    message: String,
    diags: &mut Vec<Diagnostic>,
  ) {
    let mut diag = Diagnostic::error(self.manifest_rel, site.line, rule.as_str(), message);
    if let Some(sp) = site.span {
      diag = diag.with_span(sp);
    }
    diags.push(diag);
  }
}

pub(super) struct SectionScope<'ctx, 'a> {
  ctx: &'a ManifestCtx<'ctx>,
  tbl: &'a toml::map::Map<String, toml::Value>,
  range: Option<(usize, usize)>,
  owner: &'a str,
}

impl<'ctx, 'a> SectionScope<'ctx, 'a> {
  pub(super) fn check_file_scalar(&self, key: &str, diags: &mut Vec<Diagnostic>) {
    if let Some(entry) = self.ctx.scalar_string_in_range(self.tbl, self.range, key)
      && !self.ctx.file_set.contains(normalize_rel_path(entry.value).as_str())
    {
      self.push_stale(&entry, key, "does not exist in the repository", diags);
    }
  }

  pub(super) fn check_file_array(&self, key: &str, diags: &mut Vec<Diagnostic>) {
    for entry in self.string_array(key) {
      if !self.ctx.file_set.contains(normalize_rel_path(entry.value).as_str()) {
        self.push_stale(&entry, key, "does not exist in the repository", diags);
      }
    }
  }

  pub(super) fn check_dir_scalar(&self, key: &str, diags: &mut Vec<Diagnostic>) {
    if let Some(entry) = self.ctx.scalar_string_in_range(self.tbl, self.range, key)
      && !dir_has_tracked_files(self.ctx.vfs, entry.value, EmptyDirPolicy::RequireTrackedFile)
    {
      self.push_stale(&entry, key, "matches zero repository files", diags);
    }
  }

  pub(super) fn check_dir_array(
    &self,
    key: &str,
    policy: EmptyDirPolicy,
    diags: &mut Vec<Diagnostic>,
  ) {
    for entry in self.string_array(key) {
      if !dir_has_tracked_files(self.ctx.vfs, entry.value, policy) {
        self.push_stale(&entry, key, "matches zero repository files", diags);
      }
    }
  }

  pub(super) fn check_glob_array(&self, key: &str, diags: &mut Vec<Diagnostic>) {
    for entry in self.string_array(key) {
      let norm = normalize_rel_path(entry.value);
      if !self.ctx.vfs.files().iter().any(|rel| glob_matches(&norm, rel)) {
        self.push_stale(&entry, key, "matches zero repository files", diags);
      }
    }
  }

  pub(super) fn check_target_refs(
    &self,
    valid_targets: &BTreeSet<&str>,
    diags: &mut Vec<Diagnostic>,
  ) {
    for entry in self.string_array("trigger_targets") {
      if !valid_targets.contains(entry.value) {
        self.push_stale(&entry, "trigger_targets", "does not match any `[[targets]].id`", diags);
      }
    }
  }

  pub(super) fn check_positive_and_exclude(
    &self,
    keys: (&str, &str),
    diags: &mut Vec<Diagnostic>,
  ) -> BTreeSet<&'ctx str> {
    let (pos_key, ex_key) = keys;
    let mut matched: BTreeSet<&'ctx str> = BTreeSet::new();
    for entry in self.string_array(pos_key) {
      let norm = normalize_rel_path(entry.value);
      let mut hit_any = false;
      for rel in self.ctx.vfs.files() {
        if glob_matches(&norm, rel) {
          hit_any = true;
          matched.insert(rel.as_str());
        }
      }
      if !hit_any {
        self.push_stale(&entry, pos_key, "matches zero repository files", diags);
      }
    }
    let detail = format!("excludes zero files matched by `{pos_key}`");
    let mut excluded: BTreeSet<&'ctx str> = BTreeSet::new();
    for entry in self.string_array(ex_key) {
      let norm = normalize_rel_path(entry.value);
      let mut hit_any = false;
      for &rel in &matched {
        if glob_matches(&norm, rel) {
          hit_any = true;
          excluded.insert(rel);
        }
      }
      if !hit_any {
        self.push_stale(&entry, ex_key, &detail, diags);
      }
    }
    for rel in excluded {
      matched.remove(rel);
    }
    matched
  }

  pub(super) fn scalar_site(&self, key: &str) -> DiagSite {
    self
      .ctx
      .scalar_string_in_range(self.tbl, self.range, key)
      .map_or(DiagSite { line: 1, span: None }, |entry| entry.site)
  }

  pub(super) fn check_shell_entrypoints(
    &self,
    diags: &mut Vec<Diagnostic>,
  ) -> Result<(), LintError> {
    for entry in self.string_array("shell_entrypoints") {
      let norm = normalize_rel_path(entry.value);
      if let Some(reason) = stale_shell_entrypoint_reason(self.ctx.vfs, self.ctx.file_set, &norm)? {
        self.push_stale_rule(
          &entry,
          StaleRule::ShellEntrypoint,
          ("shell_entrypoints", reason),
          diags,
        );
      }
    }
    Ok(())
  }

  pub(super) fn check_suppression_paths(
    &self,
    diags: &mut Vec<Diagnostic>,
  ) -> Result<(), LintError> {
    for entry in self.string_array("allowed_suppression_paths") {
      let norm = normalize_rel_path(entry.value);
      if !self.ctx.file_set.contains(norm.as_str()) {
        self.push_stale(
          &entry,
          "allowed_suppression_paths",
          "does not exist in the repository",
          diags,
        );
        continue;
      }
      let reason = if has_ext(&norm, "py") {
        (count_python_suppressions(self.ctx.vfs.read_utf8(&norm)?, true).0 == 0)
          .then_some("contains no allowed Python boundary suppression")
      } else if has_ext(&norm, "ts") {
        let src = self.ctx.vfs.read_utf8(&norm)?;
        (!ts_file_uses_allowed_suppression(&norm, src)).then_some(if is_test_like_path(&norm) {
          "is a test path with no allowed TypeScript boundary suppression"
        } else {
          "contains no allowed TypeScript boundary suppression"
        })
      } else {
        Some("is not a TypeScript or Python file governed by `allowed_suppression_paths`")
      };
      if let Some(why) = reason {
        self.push_stale_rule(
          &entry,
          StaleRule::SuppressionExemption,
          ("allowed_suppression_paths", why),
          diags,
        );
      }
    }
    Ok(())
  }

  pub(super) fn check_cargo_scalar(
    &self,
    key: &str,
    declared: &BTreeSet<String>,
    diags: &mut Vec<Diagnostic>,
  ) {
    if let Some(entry) = self.ctx.scalar_string_in_range(self.tbl, self.range, key)
      && !declared.contains(entry.value)
    {
      self.push_stale(
        &entry,
        key,
        "is not declared by any root workspace Cargo.toml in the repository",
        diags,
      );
    }
  }

  pub(super) fn check_target_cargo_package(&self, cargo: &CargoIndex, diags: &mut Vec<Diagnostic>) {
    let Some(entry) = self.ctx.scalar_string_in_range(self.tbl, self.range, "cargo_package") else {
      return;
    };
    if let Some(raw_manifest) = self.tbl.get("cargo_manifest").and_then(toml::Value::as_str) {
      let norm_manifest = normalize_rel_path(raw_manifest);
      if let Some(actual_pkg) = cargo.manifest_to_package.get(&norm_manifest) {
        if entry.value != actual_pkg {
          self.push_stale(
            &entry,
            "cargo_package",
            &format!("does not match `[package].name` '{actual_pkg}' in `{norm_manifest}`"),
            diags,
          );
        }
        return;
      }
    }
    if !cargo.all_packages.contains(entry.value) {
      self.push_stale(
        &entry,
        "cargo_package",
        "is not declared by any Cargo.toml in the repository",
        diags,
      );
    }
  }

  pub(super) fn string_array(&self, key: &str) -> Vec<SpannedStr<'a>> {
    self
      .tbl
      .get(key)
      .and_then(toml::Value::as_array)
      .map_or_else(Vec::new, |arr| self.ctx.string_entries_in_range(arr, self.range, key))
  }

  pub(super) fn push_stale(
    &self,
    entry: &SpannedStr<'_>,
    key: &str,
    detail: &str,
    diags: &mut Vec<Diagnostic>,
  ) {
    self.push_stale_rule(entry, StaleRule::Path, (key, detail), diags);
  }

  pub(super) fn push_stale_rule(
    &self,
    entry: &SpannedStr<'_>,
    rule: StaleRule,
    key_detail: (&str, &str),
    diags: &mut Vec<Diagnostic>,
  ) {
    let (key, detail) = key_detail;
    self.ctx.push_diag(
      entry.site,
      rule,
      format!(
        "Stale `{}.{key}` entry '{}' {detail}; update or remove it in `{}`.",
        self.owner, entry.value, self.ctx.manifest_rel
      ),
      diags,
    );
  }
}

#[derive(Default)]
pub(super) struct CargoIndex {
  pub(super) packages: BTreeSet<String>,
  pub(super) bins: BTreeSet<String>,
  pub(super) all_packages: BTreeSet<String>,
  pub(super) manifest_to_package: BTreeMap<String, String>,
  pub(super) s1_crate_deps: BTreeMap<String, BTreeSet<String>>,
}

impl CargoIndex {
  pub(super) fn build(vfs: &RepoVfs, cfg: &TarskiConfig) -> Result<Self, LintError> {
    let workspace_filter = RootWorkspaceFilter::from_vfs(vfs)?;
    let mut index = Self::default();
    for rel in vfs.files() {
      if rel != "Cargo.toml" && !rel.ends_with("/Cargo.toml") {
        continue;
      }
      let parsed: toml::Value = toml::from_str(vfs.read_utf8(rel)?)
        .map_err(|err| LintError::Parse { path: rel.clone(), message: err.to_string() })?;
      let Some(pkg_name) =
        parsed.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
      else {
        continue;
      };
      index.all_packages.insert(pkg_name.to_owned());
      index.manifest_to_package.insert(rel.clone(), pkg_name.to_owned());
      if workspace_filter.includes_manifest(rel) {
        index.packages.insert(pkg_name.to_owned());
        index.collect_binaries(rel, pkg_name, &parsed, vfs);
      }

      if rel != "Cargo.toml" && classify_stratum(&cfg.targets, rel) == Some(Stratum::S1) {
        let deps = collect_cargo_dep_tables(&parsed, false)
          .into_iter()
          .flat_map(|(_, table)| table.keys().cloned())
          .collect();
        index.s1_crate_deps.insert(pkg_name.to_owned(), deps);
      }
    }
    Ok(index)
  }

  fn collect_binaries(
    &mut self,
    manifest_rel: &str,
    pkg_name: &str,
    parsed: &toml::Value,
    vfs: &RepoVfs,
  ) {
    let crate_dir = Path::new(manifest_rel)
      .parent()
      .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
    let mut claimed_paths: BTreeSet<String> = BTreeSet::new();
    if let Some(arr) = parsed.get("bin").and_then(toml::Value::as_array) {
      for bin_entry in arr {
        if let Some(name) = bin_entry.get("name").and_then(toml::Value::as_str)
          && !name.is_empty()
        {
          self.bins.insert(name.to_owned());
        }
        if let Some(raw_path) = bin_entry.get("path").and_then(toml::Value::as_str)
          && !raw_path.is_empty()
        {
          claimed_paths.insert(resolve_posix_join(&crate_dir, raw_path));
        }
      }
    }
    let autobins =
      parsed.get("package").and_then(|p| p.get("autobins")).and_then(toml::Value::as_bool)
        != Some(false);
    if !autobins {
      return;
    }
    let main_rel = if crate_dir.is_empty() {
      "src/main.rs".to_owned()
    } else {
      format!("{crate_dir}/src/main.rs")
    };
    if vfs.is_file(&main_rel) && !claimed_paths.contains(&main_rel) {
      self.bins.insert(pkg_name.to_owned());
    }
    let bin_prefix =
      if crate_dir.is_empty() { "src/bin/".to_owned() } else { format!("{crate_dir}/src/bin/") };
    for rel in vfs.files() {
      if !claimed_paths.contains(rel.as_str())
        && let Some(tail) = rel.strip_prefix(&bin_prefix)
        && let Some(stem) = tail.strip_suffix("/main.rs").or_else(|| tail.strip_suffix(".rs"))
        && !stem.contains('/')
      {
        self.bins.insert(stem.to_owned());
      }
    }
  }
}

enum RootWorkspaceFilter {
  AllManifests,
  RootPackageOnly,
  Workspace { members: Vec<String>, exclude: Vec<String> },
}

impl RootWorkspaceFilter {
  fn from_vfs(vfs: &RepoVfs) -> Result<Self, LintError> {
    if !vfs.is_file("Cargo.toml") {
      return Ok(Self::AllManifests);
    }
    let parsed: toml::Value = toml::from_str(vfs.read_utf8("Cargo.toml")?).map_err(|err| {
      LintError::Parse { path: "Cargo.toml".to_owned(), message: err.to_string() }
    })?;
    let Some(ws) = parsed.get("workspace").and_then(toml::Value::as_table) else {
      return Ok(Self::RootPackageOnly);
    };
    let collect_patterns = |key: &str| -> Vec<String> {
      ws.get(key).and_then(toml::Value::as_array).map_or_else(Vec::new, |arr| {
        arr
          .iter()
          .filter_map(toml::Value::as_str)
          .map(|p| normalize_rel_path(p).trim_end_matches('/').to_owned())
          .filter(|p| !p.is_empty())
          .collect()
      })
    };
    Ok(Self::Workspace {
      members: collect_patterns("members"),
      exclude: collect_patterns("exclude"),
    })
  }

  fn includes_manifest(&self, manifest_rel: &str) -> bool {
    match self {
      Self::AllManifests => true,
      Self::RootPackageOnly => manifest_rel == "Cargo.toml",
      Self::Workspace { members, exclude } => {
        if manifest_rel == "Cargo.toml" {
          return true;
        }
        let crate_dir = Path::new(manifest_rel)
          .parent()
          .map_or_else(String::new, |p| normalize_rel_path(&p.to_string_lossy()));
        let trimmed = crate_dir.trim_end_matches('/');
        let is_excluded = exclude.iter().any(|ex| {
          trimmed == ex || trimmed.starts_with(&format!("{ex}/")) || glob_matches(ex, trimmed)
        });
        !is_excluded && members.iter().any(|m| trimmed == m || glob_matches(m, trimmed))
      }
    }
  }
}

fn dir_has_tracked_files(vfs: &RepoVfs, raw_dir: &str, policy: EmptyDirPolicy) -> bool {
  let norm = normalize_rel_path(raw_dir);
  let trimmed = norm.trim_end_matches('/');
  if trimmed.is_empty() {
    return !vfs.files().is_empty();
  }
  let prefix = format!("{trimmed}/");
  if vfs.files().iter().any(|rel| rel.starts_with(&prefix)) {
    return true;
  }
  matches!(policy, EmptyDirPolicy::AllowEmptyDir)
    && vfs.empty_dirs().iter().any(|dir| dir == trimmed || dir.starts_with(&prefix))
}
