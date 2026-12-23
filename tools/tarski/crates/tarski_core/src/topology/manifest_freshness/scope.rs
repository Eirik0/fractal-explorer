//! TOML span context, section-scoped freshness predicates, and Cargo crate/binary index.

use std::collections::{BTreeMap, BTreeSet};

use super::super::test_layout::stale_shell_entrypoint_reason;
use crate::config::{
  Stratum,
  TarskiConfig,
  classify_stratum,
  format_manifest_constant_literal,
  glob_matches,
  has_extension,
  line_number_at_offset,
  resolve_posix_join,
};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath, TarskiError, normalize_relative_path};
use crate::lang::{count_python_suppressions, ts_file_uses_allowed_suppression};
use crate::rules::comments::is_test_like_path;
use crate::rules::text_fix::LineIndex;
use crate::toml_scan::{
  ScannedArrayTables,
  ScannedSection,
  collect_cargo_dep_tables,
  find_toml_key_array_span,
  find_toml_key_inline_table_span,
  find_toml_key_span,
  find_toml_key_string_span,
  scan_toml_array_string_tokens,
  scan_toml_inline_table_entries,
  scan_toml_sections_list,
  scan_toml_single_section_ranges,
  scan_toml_table_array_blocks,
};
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
pub(super) struct DiagnosticSite {
  pub(super) line: usize,
  pub(super) span: Option<ByteSpan>,
}

pub(super) struct SpannedStr<'a> {
  pub(super) value: &'a str,
  pub(super) site: DiagnosticSite,
}

pub(super) struct ManifestContext<'a> {
  pub(super) vfs: &'a RepoVfs,
  pub(super) config: &'a TarskiConfig,
  pub(super) manifest_path: &'a RepoPath,
  pub(super) raw: &'a str,
  pub(super) lines: LineIndex,
  section_ranges: BTreeMap<String, (usize, usize)>,
  array_tables: ScannedArrayTables,
}

impl<'a> ManifestContext<'a> {
  pub(super) fn new(
    vfs: &'a RepoVfs,
    config: &'a TarskiConfig,
    manifest_path: &'a RepoPath,
    raw: &'a str,
  ) -> Self {
    let lines = LineIndex::new(raw);
    let section_ranges = scan_toml_single_section_ranges(raw, &lines);
    let array_tables = scan_toml_table_array_blocks(raw, &lines);
    Self { vfs, config, manifest_path, raw, lines, section_ranges, array_tables }
  }

  pub(super) const fn scope<'b>(
    &'b self,
    table: &'b toml::map::Map<String, toml::Value>,
    range: Option<(usize, usize)>,
    owner: &'b str,
  ) -> SectionScope<'a, 'b> {
    SectionScope { context: self, table, range, owner }
  }

  pub(super) fn section_body_range(&self, section: &str) -> Option<(usize, usize)> {
    self.section_ranges.get(section).map(|&(start, end)| (start + 1, end))
  }

  pub(super) fn array_block_range(&self, table_name: &str, index: usize) -> Option<(usize, usize)> {
    self
      .array_tables
      .by_name
      .get(table_name)
      .and_then(|blocks| blocks.get(index))
      .map(|block| (block.header_line + 1, block.body_end_line))
  }

  pub(super) fn string_entries_in_range<'b>(
    &self,
    array: &'b [toml::Value],
    range: Option<(usize, usize)>,
    key: &str,
  ) -> Vec<SpannedStr<'b>> {
    let tokens = range
      .and_then(|r| find_toml_key_array_span(self.raw, &self.lines, r, key))
      .map_or_else(Vec::new, |span| scan_toml_array_string_tokens(self.raw, span));
    let mut out = Vec::with_capacity(array.len());
    for (i, item) in array.iter().enumerate() {
      if let Some(value) = item.as_str() {
        let span = (tokens.len() == array.len()).then(|| tokens[i]);
        let line = span.map_or(1, |byte_span| line_number_at_offset(self.raw, byte_span.start()));
        out.push(SpannedStr { value, site: DiagnosticSite { line, span } });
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
    let line = span.map_or(1, |byte_span| line_number_at_offset(self.raw, byte_span.start()));
    Some(SpannedStr { value, site: DiagnosticSite { line, span } })
  }

  pub(super) fn push_diagnostic(
    &self,
    site: DiagnosticSite,
    rule: StaleRule,
    message: String,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let mut diagnostic = Diagnostic::error(self.manifest_path, site.line, rule.as_str(), message);
    if let Some(span) = site.span {
      diagnostic = diagnostic.with_span(span);
    }
    diagnostics.push(diagnostic);
  }
}

pub(super) struct SectionScope<'context, 'a> {
  context: &'a ManifestContext<'context>,
  table: &'a toml::map::Map<String, toml::Value>,
  range: Option<(usize, usize)>,
  owner: &'a str,
}

impl<'context, 'a> SectionScope<'context, 'a> {
  pub(super) fn check_file_scalar(&self, key: &str, diagnostics: &mut Vec<Diagnostic>) {
    if let Some(entry) = self.context.scalar_string_in_range(self.table, self.range, key)
      && self.context.vfs.find_file(entry.value).is_none()
    {
      self.push_stale(&entry, key, "does not exist in the repository", diagnostics);
    }
  }

  pub(super) fn check_file_array(&self, key: &str, diagnostics: &mut Vec<Diagnostic>) {
    for entry in self.string_array(key) {
      if self.context.vfs.find_file(entry.value).is_none() {
        self.push_stale(&entry, key, "does not exist in the repository", diagnostics);
      }
    }
  }

  pub(super) fn check_manifest_constants(
    &self,
    parsed: &toml::Value,
    contract_index: usize,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let Some(entries) = self.table.get("manifest_constants").and_then(toml::Value::as_table) else {
      return;
    };
    let rust_constants: Vec<String> =
      self.table.get("constants").and_then(toml::Value::as_array).map_or_default(|array| {
        array.iter().filter_map(toml::Value::as_str).map(str::to_owned).collect()
      });
    let mut inline_spans = None;
    let mut scanned_sections = None;
    let mut fallback_site = None;
    for (const_name, raw_value) in entries {
      let Some(dotted_path) = raw_value.as_str() else {
        continue;
      };
      if let Err(error) =
        format_manifest_constant_literal(const_name, dotted_path, parsed, &rust_constants)
      {
        let inline = inline_spans.get_or_insert_with(|| self.manifest_constant_inline_spans());
        let sub_table = if inline.is_empty() {
          let sections = scanned_sections
            .get_or_insert_with(|| scan_toml_sections_list(self.context.raw, &self.context.lines));
          self
            .context
            .array_tables
            .by_name
            .get("contracts")
            .and_then(|blocks| blocks.get(contract_index))
            .and_then(|block| {
              self.context.array_tables.find_attached_sub_table(
                sections,
                block.header_line,
                "contracts.manifest_constants",
              )
            })
        } else {
          None
        };
        let span =
          self.resolve_manifest_constant_span(const_name, error.targets_name(), inline, sub_table);
        let site = span.map_or_else(
          || *fallback_site.get_or_insert_with(|| self.scalar_site("output")),
          |byte_span| DiagnosticSite {
            line: line_number_at_offset(self.context.raw, byte_span.start()),
            span: Some(byte_span),
          },
        );
        let value = if error.targets_name() { const_name.as_str() } else { dotted_path };
        let entry = SpannedStr { value, site };
        let key_label = format!("manifest_constants.{const_name}");
        self.push_stale(&entry, &key_label, &error.to_string(), diagnostics);
      }
    }
  }

  pub(super) fn check_dir_scalar(&self, key: &str, diagnostics: &mut Vec<Diagnostic>) {
    if let Some(entry) = self.context.scalar_string_in_range(self.table, self.range, key)
      && !dir_has_tracked_files(self.context.vfs, entry.value, EmptyDirPolicy::RequireTrackedFile)
    {
      self.push_stale(&entry, key, "matches zero repository files", diagnostics);
    }
  }

  pub(super) fn check_dir_array(
    &self,
    key: &str,
    policy: EmptyDirPolicy,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    for entry in self.string_array(key) {
      if !dir_has_tracked_files(self.context.vfs, entry.value, policy) {
        self.push_stale(&entry, key, "matches zero repository files", diagnostics);
      }
    }
  }

  pub(super) fn check_glob_array(&self, key: &str, diagnostics: &mut Vec<Diagnostic>) {
    for entry in self.string_array(key) {
      let norm = normalize_relative_path(entry.value);
      if !self.context.vfs.files().iter().any(|path| glob_matches(&norm, path.as_str())) {
        self.push_stale(&entry, key, "matches zero repository files", diagnostics);
      }
    }
  }

  pub(super) fn check_target_refs(
    &self,
    valid_targets: &BTreeSet<&str>,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    for entry in self.string_array("trigger_targets") {
      if !valid_targets.contains(entry.value) {
        self.push_stale(
          &entry,
          "trigger_targets",
          "does not match any `[[targets]].id`",
          diagnostics,
        );
      }
    }
  }

  pub(super) fn check_positive_and_exclude(
    &self,
    keys: (&str, &str),
    diagnostics: &mut Vec<Diagnostic>,
  ) -> BTreeSet<&'context str> {
    let (positive_key, ex_key) = keys;
    let mut matched: BTreeSet<&'context str> = BTreeSet::new();
    for entry in self.string_array(positive_key) {
      let norm = normalize_relative_path(entry.value);
      let mut hit_any = false;
      for path in self.context.vfs.files() {
        if glob_matches(&norm, path.as_str()) {
          hit_any = true;
          matched.insert(path.as_str());
        }
      }
      if !hit_any {
        self.push_stale(&entry, positive_key, "matches zero repository files", diagnostics);
      }
    }
    let detail = format!("excludes zero files matched by `{positive_key}`");
    let mut excluded: BTreeSet<&'context str> = BTreeSet::new();
    for entry in self.string_array(ex_key) {
      let norm = normalize_relative_path(entry.value);
      let mut hit_any = false;
      for &path in &matched {
        if glob_matches(&norm, path) {
          hit_any = true;
          excluded.insert(path);
        }
      }
      if !hit_any {
        self.push_stale(&entry, ex_key, &detail, diagnostics);
      }
    }
    for path in excluded {
      matched.remove(path);
    }
    matched
  }

  pub(super) fn scalar_site(&self, key: &str) -> DiagnosticSite {
    self
      .context
      .scalar_string_in_range(self.table, self.range, key)
      .map_or(DiagnosticSite { line: 1, span: None }, |entry| entry.site)
  }

  pub(super) fn check_shell_entrypoints(
    &self,
    diagnostics: &mut Vec<Diagnostic>,
  ) -> Result<(), TarskiError> {
    for entry in self.string_array("shell_entrypoints") {
      if let Some(reason) = stale_shell_entrypoint_reason(self.context.vfs, entry.value)? {
        self.push_stale_rule(
          &entry,
          StaleRule::ShellEntrypoint,
          ("shell_entrypoints", reason),
          diagnostics,
        );
      }
    }
    Ok(())
  }

  pub(super) fn check_suppression_paths(
    &self,
    diagnostics: &mut Vec<Diagnostic>,
  ) -> Result<(), TarskiError> {
    for entry in self.string_array("allowed_suppression_paths") {
      let Some(target_path) = self.context.vfs.find_file(entry.value) else {
        self.push_stale(
          &entry,
          "allowed_suppression_paths",
          "does not exist in the repository",
          diagnostics,
        );
        continue;
      };
      let reason = if has_extension(target_path.as_str(), "py") {
        (count_python_suppressions(self.context.vfs.read_utf8(target_path)?, true).0 == 0)
          .then_some("contains no allowed Python boundary suppression")
      } else if has_extension(target_path.as_str(), "ts") {
        let source = self.context.vfs.read_utf8(target_path)?;
        (!ts_file_uses_allowed_suppression(target_path, source)).then_some(
          if is_test_like_path(target_path.as_str()) {
            "is a test path with no allowed TypeScript boundary suppression"
          } else {
            "contains no allowed TypeScript boundary suppression"
          },
        )
      } else {
        Some("is not a TypeScript or Python file governed by `allowed_suppression_paths`")
      };
      if let Some(why) = reason {
        self.push_stale_rule(
          &entry,
          StaleRule::SuppressionExemption,
          ("allowed_suppression_paths", why),
          diagnostics,
        );
      }
    }
    Ok(())
  }

  pub(super) fn check_cargo_scalar(
    &self,
    key: &str,
    declared: &BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    if let Some(entry) = self.context.scalar_string_in_range(self.table, self.range, key)
      && !declared.contains(entry.value)
    {
      self.push_stale(
        &entry,
        key,
        "is not declared by any root workspace Cargo.toml in the repository",
        diagnostics,
      );
    }
  }

  pub(super) fn check_target_cargo_package(
    &self,
    cargo: &CargoIndex,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let Some(entry) = self.context.scalar_string_in_range(self.table, self.range, "cargo_package")
    else {
      return;
    };
    if let Some(raw_manifest) = self.table.get("cargo_manifest").and_then(toml::Value::as_str) {
      let norm_manifest = normalize_relative_path(raw_manifest);
      if let Some(actual_package) = cargo.manifest_to_package.get(norm_manifest.as_str()) {
        if entry.value != actual_package {
          self.push_stale(
            &entry,
            "cargo_package",
            &format!("does not match `[package].name` '{actual_package}' in `{norm_manifest}`"),
            diagnostics,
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
        diagnostics,
      );
    }
  }

  pub(super) fn string_array(&self, key: &str) -> Vec<SpannedStr<'a>> {
    self
      .table
      .get(key)
      .and_then(toml::Value::as_array)
      .map_or_else(Vec::new, |array| self.context.string_entries_in_range(array, self.range, key))
  }

  pub(super) fn push_stale(
    &self,
    entry: &SpannedStr<'_>,
    key: &str,
    detail: &str,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    self.push_stale_rule(entry, StaleRule::Path, (key, detail), diagnostics);
  }

  pub(super) fn push_stale_rule(
    &self,
    entry: &SpannedStr<'_>,
    rule: StaleRule,
    key_detail: (&str, &str),
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let (key, detail) = key_detail;
    self.context.push_diagnostic(
      entry.site,
      rule,
      format!(
        "Stale `{}.{key}` entry '{}' {detail}; update or remove it in `{}`.",
        self.owner, entry.value, self.context.manifest_path
      ),
      diagnostics,
    );
  }

  fn manifest_constant_inline_spans(&self) -> InlineConstantSpans {
    self
      .range
      .and_then(|r| {
        find_toml_key_inline_table_span(
          self.context.raw,
          &self.context.lines,
          r,
          "manifest_constants",
        )
      })
      .map_or_default(|table_span| {
        scan_toml_inline_table_entries(self.context.raw, table_span)
          .into_iter()
          .map(|entry| (entry.key, (entry.key_span, entry.value_span)))
          .collect()
      })
  }

  fn resolve_manifest_constant_span(
    &self,
    const_name: &str,
    target_name: bool,
    inline_spans: &InlineConstantSpans,
    sub_table: Option<&ScannedSection>,
  ) -> Option<ByteSpan> {
    if let Some(&(key_span, value_span)) = inline_spans.get(const_name) {
      return Some(if target_name { key_span } else { value_span });
    }
    if let Some(section) = sub_table
      && let Some(entry) = section.keys.iter().find(|entry| entry.key == const_name)
    {
      if target_name {
        return Some(entry.key_span);
      }
      return find_toml_key_string_span(
        self.context.raw,
        &self.context.lines,
        (entry.start_line, entry.end_line),
        const_name,
      );
    }
    let dotted_key = format!("manifest_constants.{const_name}");
    self.range.and_then(|r| {
      if target_name {
        find_toml_key_span(self.context.raw, &self.context.lines, r, &dotted_key).map(|key_span| {
          ByteSpan::new(key_span.end().saturating_sub(const_name.len()), key_span.end())
        })
      } else {
        find_toml_key_string_span(self.context.raw, &self.context.lines, r, &dotted_key)
      }
    })
  }
}

#[derive(Default)]
pub(super) struct CargoIndex {
  pub(super) packages: BTreeSet<String>,
  pub(super) bins: BTreeSet<String>,
  pub(super) all_packages: BTreeSet<String>,
  pub(super) manifest_to_package: BTreeMap<RepoPath, String>,
  pub(super) s1_crate_deps: BTreeMap<String, BTreeSet<String>>,
}

impl CargoIndex {
  pub(super) fn build(vfs: &RepoVfs, config: &TarskiConfig) -> Result<Self, TarskiError> {
    let workspace_filter = RootWorkspaceFilter::from_vfs(vfs)?;
    let mut index = Self::default();
    for path in vfs.files() {
      if path.as_str() != "Cargo.toml" && !path.as_str().ends_with("/Cargo.toml") {
        continue;
      }
      let parsed: toml::Value = toml::from_str(vfs.read_utf8(path)?)
        .map_err(|error| TarskiError::Parse { path: path.clone(), message: error.to_string() })?;
      let Some(package_name) =
        parsed.get("package").and_then(|p| p.get("name")).and_then(toml::Value::as_str)
      else {
        continue;
      };
      index.all_packages.insert(package_name.to_owned());
      index.manifest_to_package.insert(path.clone(), package_name.to_owned());
      if workspace_filter.includes_manifest(path) {
        index.packages.insert(package_name.to_owned());
        index.collect_binaries(path, package_name, &parsed, vfs);
      }

      if path.as_str() != "Cargo.toml"
        && classify_stratum(&config.targets, path.as_str()) == Some(Stratum::S1)
      {
        let deps = collect_cargo_dep_tables(&parsed, false)
          .into_iter()
          .flat_map(|(_, table)| table.keys().cloned())
          .collect();
        index.s1_crate_deps.insert(package_name.to_owned(), deps);
      }
    }
    Ok(index)
  }

  fn collect_binaries(
    &mut self,
    manifest_path: &RepoPath,
    package_name: &str,
    parsed: &toml::Value,
    vfs: &RepoVfs,
  ) {
    let crate_dir = manifest_path.parent_dir();
    let mut claimed_paths: BTreeSet<String> = BTreeSet::new();
    if let Some(array) = parsed.get("bin").and_then(toml::Value::as_array) {
      for bin_entry in array {
        if let Some(name) = bin_entry.get("name").and_then(toml::Value::as_str)
          && !name.is_empty()
        {
          self.bins.insert(name.to_owned());
        }
        if let Some(raw_path) = bin_entry.get("path").and_then(toml::Value::as_str)
          && !raw_path.is_empty()
        {
          claimed_paths.insert(resolve_posix_join(crate_dir, raw_path));
        }
      }
    }
    let autobins =
      parsed.get("package").and_then(|p| p.get("autobins")).and_then(toml::Value::as_bool)
        != Some(false);
    if !autobins {
      return;
    }
    let main_path = if crate_dir.is_empty() {
      "src/main.rs".to_owned()
    } else {
      format!("{crate_dir}/src/main.rs")
    };
    if vfs.find_file(&main_path).is_some() && !claimed_paths.contains(&main_path) {
      self.bins.insert(package_name.to_owned());
    }
    let bin_prefix =
      if crate_dir.is_empty() { "src/bin/".to_owned() } else { format!("{crate_dir}/src/bin/") };
    for path in vfs.files() {
      if !claimed_paths.contains(path.as_str())
        && let Some(tail) = path.as_str().strip_prefix(&bin_prefix)
        && let Some(stem) = tail.strip_suffix("/main.rs").or_else(|| tail.strip_suffix(".rs"))
        && !stem.contains('/')
      {
        self.bins.insert(stem.to_owned());
      }
    }
  }
}

type InlineConstantSpans = BTreeMap<String, (ByteSpan, ByteSpan)>;

enum RootWorkspaceFilter {
  AllManifests,
  RootPackageOnly,
  Workspace { members: Vec<String>, exclude: Vec<String> },
}

impl RootWorkspaceFilter {
  fn from_vfs(vfs: &RepoVfs) -> Result<Self, TarskiError> {
    let Some(cargo_path) = vfs.find_file("Cargo.toml") else {
      return Ok(Self::AllManifests);
    };
    let parsed: toml::Value = toml::from_str(vfs.read_utf8(cargo_path)?).map_err(|error| {
      TarskiError::Parse { path: cargo_path.clone(), message: error.to_string() }
    })?;
    let Some(workspace) = parsed.get("workspace").and_then(toml::Value::as_table) else {
      return Ok(Self::RootPackageOnly);
    };
    let collect_patterns = |key: &str| -> Vec<String> {
      workspace.get(key).and_then(toml::Value::as_array).map_or_else(Vec::new, |array| {
        array
          .iter()
          .filter_map(toml::Value::as_str)
          .map(|p| normalize_relative_path(p).trim_end_matches('/').to_owned())
          .filter(|p| !p.is_empty())
          .collect()
      })
    };
    Ok(Self::Workspace {
      members: collect_patterns("members"),
      exclude: collect_patterns("exclude"),
    })
  }

  fn includes_manifest(&self, manifest_path: &RepoPath) -> bool {
    match self {
      Self::AllManifests => true,
      Self::RootPackageOnly => manifest_path.as_str() == "Cargo.toml",
      Self::Workspace { members, exclude } => {
        if manifest_path.as_str() == "Cargo.toml" {
          return true;
        }
        let trimmed = manifest_path.parent_dir().trim_end_matches('/');
        let is_excluded = exclude.iter().any(|ex| {
          trimmed == ex || trimmed.starts_with(&format!("{ex}/")) || glob_matches(ex, trimmed)
        });
        !is_excluded && members.iter().any(|m| trimmed == m || glob_matches(m, trimmed))
      }
    }
  }
}

fn dir_has_tracked_files(vfs: &RepoVfs, raw_dir: &str, policy: EmptyDirPolicy) -> bool {
  let norm = normalize_relative_path(raw_dir);
  let trimmed = norm.trim_end_matches('/');
  if trimmed.is_empty() {
    return !vfs.files().is_empty();
  }
  let prefix = format!("{trimmed}/");
  if vfs.files().iter().any(|path| path.as_str().starts_with(&prefix)) {
    return true;
  }
  matches!(policy, EmptyDirPolicy::AllowEmptyDir)
    && vfs
      .empty_dirs()
      .iter()
      .any(|dir| dir.as_str() == trimmed || dir.as_str().starts_with(&prefix))
}
