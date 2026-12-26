//! Declarative `tarski.toml` policy, `project.toml` Target-DAG, rule waiver filtering,
//! stratum classification, and POSIX globbing.

mod naming;
mod waivers;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

pub use self::naming::{NamingConfig, ReplacementHints, ScopedNamingRule};
use self::naming::{RawPolicyNamingManifest, RawProjectNamingManifest, validate_and_build_naming};
pub(crate) use self::naming::{mask_allowed_compounds, tokenize_subwords};
use self::waivers::DEFAULT_WAIVERS_PATH;
pub use self::waivers::{
  STALE_WAIVER_RULE,
  WaiverMap,
  WaiverSet,
  filter_and_check_waivers,
  filter_file_waivers,
  load_waivers_from_vfs,
  parse_waiver_set,
  parse_waivers,
};
use crate::diagnostics::{
  RepoPath,
  TarskiError,
  canonical_relative_cow,
  normalize_relative_path,
  posix_extension,
  posix_file_name,
};
use crate::vfs::{IgnorePolicy, RepoVfs};

pub const DEFAULT_CONFIG_NAME: &str = "tarski.toml";
pub const MAX_SAFE_JS_INTEGER: u128 = 9_007_199_254_740_991;
const DEFAULT_AGENTS_MD_PATH: &str = "AGENTS.md";
const DEFAULT_PROJECT_MANIFEST: &str = "project.toml";
const DEFAULT_PROOFS_DIR: &str = "docs/proofs";
const DEFAULT_PROOFS_PREFIX: &str = "proof-ref";
pub(crate) const GOVERNED_MARKDOWN_ROOT_FILES: &[&str] = &[DEFAULT_AGENTS_MD_PATH, "README.md"];
pub(crate) const GOVERNED_MARKDOWN_DIRS: &[&str] = &[".agents", "docs"];

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Stratum {
  #[default]
  S0,
  S1,
  S2,
}

#[derive(Clone, Debug, Default)]
pub struct TarskiConfig {
  pub general: GeneralConfig,
  pub naming: NamingConfig,
  pub proofs: ProofsConfig,
  pub project: ProjectIdentityConfig,
  pub portable_roots: Vec<String>,
  pub topology: TopologyConfig,
  pub targets: Vec<TargetSpec>,
  pub thresholds: Vec<ThresholdSpec>,
  pub contracts: Vec<ContractSpec>,
}

impl TarskiConfig {
  #[must_use]
  pub fn is_policy_or_waiver_manifest(&self, path: &RepoPath) -> bool {
    self.is_policy_manifest(path) || path == &self.general.waivers_path
  }

  #[must_use]
  pub fn is_policy_manifest(&self, path: &RepoPath) -> bool {
    path.as_str() == DEFAULT_CONFIG_NAME || path == &self.general.project_manifest_path
  }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct ProofsConfig {
  #[serde(default = "default_proofs_dir")]
  pub dir: String,
  #[serde(default = "default_proofs_prefix")]
  pub prefix: String,
}

impl Default for ProofsConfig {
  fn default() -> Self {
    Self { dir: default_proofs_dir(), prefix: default_proofs_prefix() }
  }
}

impl ProofsConfig {
  #[must_use]
  pub fn dir_prefix(&self) -> String {
    format!("{}/", self.normalized_dir())
  }

  #[must_use]
  pub fn marker(&self) -> String {
    format!("{}:", self.normalized_prefix())
  }

  #[must_use]
  pub fn plain_prefix(&self) -> String {
    format!("{}: ", self.normalized_prefix())
  }

  #[must_use]
  pub fn pill_prefix(&self) -> String {
    format!("`{}: ", self.normalized_prefix())
  }

  #[must_use]
  pub fn normalized_dir(&self) -> String {
    let norm = normalize_relative_path(&self.dir);
    let trimmed = norm.trim_end_matches('/');
    if trimmed.is_empty() { DEFAULT_PROOFS_DIR.to_owned() } else { trimmed.to_owned() }
  }

  #[must_use]
  pub fn normalized_prefix(&self) -> &str {
    let trimmed = self.prefix.trim().trim_end_matches(':');
    if trimmed.is_empty() { DEFAULT_PROOFS_PREFIX } else { trimmed }
  }
}

#[derive(Clone, Debug, Deserialize)]
pub struct GeneralConfig {
  pub agents_md_hard_max_bytes: usize,
  pub agents_md_path: RepoPath,
  pub agents_md_soft_max_bytes: usize,
  #[serde(default)]
  pub banned_barrel_filenames: Vec<String>,
  #[serde(default)]
  pub banned_extensions: Vec<String>,
  #[serde(default)]
  pub banned_hub_stems: Vec<String>,
  #[serde(default)]
  pub binary_asset_extensions: Vec<String>,
  pub max_dir_stems: usize,
  pub max_doc_fence_columns: usize,
  #[serde(default)]
  pub max_file_bytes: Option<usize>,
  #[serde(default)]
  pub max_file_lines: Option<usize>,
  #[serde(default = "default_project_manifest_path")]
  pub project_manifest_path: RepoPath,
  #[serde(default = "default_use_gitignore")]
  pub use_gitignore: bool,
  pub waivers_path: RepoPath,
}

impl Default for GeneralConfig {
  fn default() -> Self {
    Self {
      agents_md_hard_max_bytes: 0,
      agents_md_path: RepoPath::new(DEFAULT_AGENTS_MD_PATH),
      agents_md_soft_max_bytes: 0,
      banned_barrel_filenames: Vec::new(),
      banned_extensions: Vec::new(),
      banned_hub_stems: Vec::new(),
      binary_asset_extensions: Vec::new(),
      max_dir_stems: 0,
      max_doc_fence_columns: 0,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: default_project_manifest_path(),
      use_gitignore: default_use_gitignore(),
      waivers_path: RepoPath::new(DEFAULT_WAIVERS_PATH),
    }
  }
}

impl GeneralConfig {
  #[must_use]
  pub fn is_binary_asset(&self, path: &RepoPath) -> bool {
    let Some(actual) = path.extension() else {
      return false;
    };
    self.binary_asset_extensions.iter().any(|configured| {
      normalize_binary_asset_extension(configured)
        .is_some_and(|expected| actual.eq_ignore_ascii_case(expected))
    })
  }

  #[must_use]
  pub fn normalized_binary_asset_extensions(&self) -> BTreeSet<String> {
    self
      .binary_asset_extensions
      .iter()
      .filter_map(|raw| normalize_binary_asset_extension(raw).map(str::to_ascii_lowercase))
      .collect()
  }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProjectIdentityConfig {
  #[serde(default)]
  pub banned_project_identifiers: Vec<String>,
  #[serde(default)]
  pub portable_exempt_paths: Vec<String>,
  #[serde(default)]
  pub ui_bundle_dir: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TopologyConfig {
  #[serde(default)]
  pub allowed_suppression_paths: BTreeSet<RepoPath>,
  #[serde(default)]
  pub checked_dir_roots: BTreeSet<RepoPath>,
  #[serde(default)]
  pub host_packages: BTreeSet<RepoPath>,
  #[serde(default)]
  pub peer_family_dirs: BTreeSet<RepoPath>,
  #[serde(default)]
  pub production_tsconfigs: Vec<RepoPath>,
  #[serde(default)]
  pub s1_crate_allowed_deps: BTreeMap<String, BTreeSet<String>>,
  #[serde(default)]
  pub shell_entrypoints: BTreeSet<RepoPath>,
  #[serde(default)]
  pub zero_dep_npm_packages: Vec<RepoPath>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TargetSpec {
  #[serde(default)]
  pub artifact_deps: Vec<String>,
  #[serde(default)]
  pub cargo_manifest: Option<String>,
  #[serde(default)]
  pub cargo_package: Option<String>,
  #[serde(default)]
  pub deps: Vec<String>,
  #[serde(default)]
  pub exclude_paths: Vec<String>,
  pub id: String,
  #[serde(default)]
  pub paths: Vec<String>,
  pub stratum: Stratum,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ThresholdSpec {
  pub file: RepoPath,
  pub format: String,
  pub keys: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ContractSpec {
  #[serde(default)]
  pub constants: Vec<String>,
  #[serde(default)]
  pub manifest_constants: BTreeMap<String, String>,
  pub output: RepoPath,
  #[serde(default)]
  pub sources: Vec<RepoPath>,
  #[serde(default)]
  pub types: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ManifestConstantError {
  InvalidName,
  DuplicateConstant,
  MissingKey,
  UnsupportedKind,
  UnsafeInteger { value: i64 },
  NonFiniteFloat,
}

impl ManifestConstantError {
  #[must_use]
  pub const fn targets_name(&self) -> bool {
    matches!(self, Self::InvalidName | Self::DuplicateConstant)
  }
}

impl fmt::Display for ManifestConstantError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidName => f.write_str("must be a valid UPPER_CASE identifier"),
      Self::DuplicateConstant => {
        f.write_str("duplicates a constant already declared in `constants`")
      }
      Self::MissingKey => f.write_str("does not resolve to any key in the project manifest"),
      Self::UnsupportedKind => {
        f.write_str("must resolve to a scalar integer, float, string, or boolean")
      }
      Self::UnsafeInteger { value } => {
        write!(f, "resolves to {value}, which exceeds IEEE-754 2^53 - 1")
      }
      Self::NonFiniteFloat => f.write_str("must resolve to a finite float"),
    }
  }
}

impl std::error::Error for ManifestConstantError {}

#[derive(Clone, Debug, Default, Deserialize)]
struct FrameworkTopologyManifest {
  #[serde(default)]
  allowed_suppression_paths: BTreeSet<RepoPath>,
  #[serde(default)]
  checked_dir_roots: BTreeSet<RepoPath>,
  #[serde(default)]
  peer_family_dirs: BTreeSet<RepoPath>,
  #[serde(default)]
  portable_roots: Vec<String>,
  #[serde(default)]
  shell_entrypoints: BTreeSet<RepoPath>,
}

#[derive(Clone, Debug, Deserialize)]
struct PolicyManifest {
  general: GeneralConfig,
  #[serde(default)]
  framework_topology: FrameworkTopologyManifest,
  #[serde(default)]
  naming: RawPolicyNamingManifest,
  #[serde(default)]
  proofs: ProofsConfig,
  #[serde(default)]
  thresholds: Vec<ThresholdSpec>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ProjectManifest {
  #[serde(default)]
  naming: RawProjectNamingManifest,
  #[serde(default)]
  project: ProjectIdentityConfig,
  #[serde(default)]
  topology: TopologyConfig,
  #[serde(default)]
  targets: Vec<TargetSpec>,
  #[serde(default)]
  contracts: Vec<ContractSpec>,
}

/// Load `tarski.toml` and optional project manifest from `vfs` in a single TOML parse per file.
///
/// # Errors
///
/// Returns `TarskiError` when a manifest cannot be read as UTF-8 or parsed as TOML.
pub fn load_config_from_vfs(vfs: &RepoVfs) -> Result<TarskiConfig, TarskiError> {
  let policy_raw = vfs.read_utf8(&RepoPath::new(DEFAULT_CONFIG_NAME))?;
  load_config_with(policy_raw, |project_path| {
    if vfs.is_file(project_path) {
      Ok(Some(Cow::Borrowed(vfs.read_utf8(project_path)?)))
    } else {
      Ok(None)
    }
  })
}

/// Parse `tarski.toml` once and optionally load and merge its referenced project manifest.
///
/// # Errors
///
/// Returns `TarskiError` when either manifest fails loading or TOML deserialization.
pub fn load_config_with<'a, F>(
  policy_raw: &str,
  mut load_project: F,
) -> Result<TarskiConfig, TarskiError>
where
  F: FnMut(&RepoPath) -> Result<Option<Cow<'a, str>>, TarskiError>,
{
  let policy = parse_policy_manifest(policy_raw)?;
  let project = match load_project(&policy.general.project_manifest_path)? {
    Some(raw) => Some(parse_project_manifest(&policy.general.project_manifest_path, &raw)?),
    None => None,
  };
  merge_manifests(policy, project)
}

/// Parse `tarski.toml` policy text and optional `project.toml` manifest text.
///
/// # Errors
///
/// Returns `TarskiError::Parse` when either TOML document fails deserialization.
pub fn parse_config(
  policy_raw: &str,
  project_raw: Option<(&RepoPath, &str)>,
) -> Result<TarskiConfig, TarskiError> {
  let policy = parse_policy_manifest(policy_raw)?;
  let project = match project_raw {
    Some((project_path, raw)) => Some(parse_project_manifest(project_path, raw)?),
    None => None,
  };
  merge_manifests(policy, project)
}

#[must_use]
pub fn extract_allowed_suppression_paths(raw_toml: &str) -> BTreeSet<RepoPath> {
  let Ok(parsed) = toml::from_str::<toml::Value>(raw_toml) else {
    return BTreeSet::new();
  };
  let mut out = BTreeSet::new();
  for section in ["framework_topology", "topology"] {
    if let Some(array) = parsed
      .get(section)
      .and_then(|section_value| section_value.get("allowed_suppression_paths"))
      .and_then(toml::Value::as_array)
    {
      for item in array.iter().filter_map(toml::Value::as_str) {
        if let Ok(path) = RepoPath::try_new(item) {
          out.insert(path);
        }
      }
    }
  }
  out
}

#[must_use]
pub fn extract_binary_asset_extensions(raw_toml: &str) -> BTreeSet<String> {
  let Ok(parsed) = toml::from_str::<toml::Value>(raw_toml) else {
    return BTreeSet::new();
  };
  parsed
    .get("general")
    .and_then(|general| general.get("binary_asset_extensions"))
    .and_then(toml::Value::as_array)
    .into_iter()
    .flatten()
    .filter_map(toml::Value::as_str)
    .filter_map(|raw| normalize_binary_asset_extension(raw).map(str::to_ascii_lowercase))
    .collect()
}

#[must_use]
pub fn classify_stratum(targets: &[TargetSpec], relative_path: &str) -> Option<Stratum> {
  let norm = canonical_relative_cow(relative_path);
  [Stratum::S2, Stratum::S0, Stratum::S1].into_iter().find(|&stratum| {
    targets.iter().any(|target| target.stratum == stratum && target_matches_path(target, &norm))
  })
}

#[must_use]
pub fn has_extension(path: &str, expected: &str) -> bool {
  posix_extension(posix_file_name(path))
    .is_some_and(|extension| extension.eq_ignore_ascii_case(expected))
}

#[must_use]
pub fn collect_dir_stems(
  files: &[RepoPath],
  config: &TarskiConfig,
) -> BTreeMap<RepoPath, BTreeSet<String>> {
  let mut stems_by_dir: BTreeMap<RepoPath, BTreeSet<String>> = BTreeMap::new();
  for file_path in files {
    if config.general.is_binary_asset(file_path) {
      continue;
    }
    let dir = file_path.parent_dir();
    if !dir.is_empty() && is_general_stem_dir(dir, config) {
      let stem = logical_stem_for_filename(file_path);
      if let Some(stems) = stems_by_dir.get_mut(dir) {
        stems.insert(stem);
      } else {
        stems_by_dir.insert(RepoPath::new(dir), BTreeSet::from([stem]));
      }
    }
  }
  stems_by_dir
}

/// Validate a `[[contracts]].manifest_constants` entry and render its TypeScript scalar literal.
///
/// # Errors
///
/// Returns [`ManifestConstantError`] when `const_name` is not `UPPER_CASE`, collides with
/// `rust_constants`, fails dotted-key lookup in `manifest`, or resolves to a non-scalar,
/// non-finite, or out-of-range integer value.
pub fn format_manifest_constant_literal(
  const_name: &str,
  key_path: &str,
  manifest: &toml::Value,
  rust_constants: &[String],
) -> Result<String, ManifestConstantError> {
  if !is_valid_upper_const_name(const_name) {
    return Err(ManifestConstantError::InvalidName);
  }
  if rust_constants.iter().any(|existing| existing == const_name) {
    return Err(ManifestConstantError::DuplicateConstant);
  }
  let value =
    resolve_manifest_dotted_key(manifest, key_path).ok_or(ManifestConstantError::MissingKey)?;
  match value {
    toml::Value::Integer(int_value) => {
      if u128::from(int_value.unsigned_abs()) > MAX_SAFE_JS_INTEGER {
        return Err(ManifestConstantError::UnsafeInteger { value: *int_value });
      }
      Ok(int_value.to_string())
    }
    toml::Value::Float(float_value) => {
      if !float_value.is_finite() {
        return Err(ManifestConstantError::NonFiniteFloat);
      }
      Ok(float_value.to_string())
    }
    toml::Value::String(string_value) => Ok(format!("{string_value:?}")),
    toml::Value::Boolean(bool_value) => Ok(bool_value.to_string()),
    _ => Err(ManifestConstantError::UnsupportedKind),
  }
}

#[must_use]
pub fn strip_jsonc_comments(raw: &str) -> String {
  let mut out = String::with_capacity(raw.len());
  let mut index = 0;
  let mut in_string = false;
  while index < raw.len() {
    let tail = &raw[index..];
    if in_string {
      let mut chars = tail.chars();
      let Some(character) = chars.next() else {
        break;
      };
      out.push(character);
      index += character.len_utf8();
      if character == '\\'
        && let Some(escaped) = chars.next()
      {
        out.push(escaped);
        index += escaped.len_utf8();
      } else if character == '"' {
        in_string = false;
      }
    } else if tail.starts_with('"') {
      in_string = true;
      out.push('"');
      index += 1;
    } else if tail.starts_with("//") {
      index += 2;
      while index < raw.len() && !matches!(raw.as_bytes()[index], b'\n' | b'\r') {
        index += 1;
      }
    } else if tail.starts_with("/*") {
      let after_open = &raw[index + 2..];
      if let Some(close_offset) = after_open.find("*/") {
        for character in after_open[..close_offset].chars() {
          if character == '\n' {
            out.push('\n');
          }
        }
        index += 2 + close_offset + 2;
      } else {
        break;
      }
    } else {
      let character = tail.chars().next().unwrap_or('\0');
      out.push(character);
      index += character.len_utf8().max(1);
    }
  }
  out
}

/// Peek `[general].use_gitignore` from raw `tarski.toml` text via typed `serde` deserialization,
/// defaulting to `IgnorePolicy::RespectGitignore` on missing or malformed manifests.
#[must_use]
pub fn peek_ignore_policy(policy_raw: &str) -> IgnorePolicy {
  let use_gitignore = toml::from_str::<RawIgnorePolicyManifest>(policy_raw)
    .ok()
    .and_then(|manifest| manifest.general.use_gitignore)
    .unwrap_or(true);
  IgnorePolicy::from_use_gitignore(use_gitignore)
}

#[derive(Deserialize)]
struct RawIgnorePolicyManifest {
  #[serde(default)]
  general: RawIgnorePolicyGeneral,
}

#[derive(Default, Deserialize)]
struct RawIgnorePolicyGeneral {
  use_gitignore: Option<bool>,
}

#[must_use]
pub(crate) fn target_matches_path(target: &TargetSpec, relative_path: &str) -> bool {
  let norm = canonical_relative_cow(relative_path);
  target.paths.iter().any(|pattern| glob_matches(pattern, &norm))
    && !target.exclude_paths.iter().any(|pattern| glob_matches(pattern, &norm))
}

#[must_use]
pub(crate) fn glob_matches(pattern: &str, path: &str) -> bool {
  let pattern_parts: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
  let target_parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
  match_segments(&pattern_parts, &target_parts)
}

#[must_use]
pub(crate) fn line_number_at_offset(source: &str, byte_offset: usize) -> usize {
  let clamped = byte_offset.min(source.len());
  source.as_bytes()[..clamped].split(|&b| b == b'\n').count()
}

#[must_use]
pub(crate) fn resolve_posix_join(parent_dir: &str, relative_target: &str) -> String {
  let mut stack: Vec<&str> =
    parent_dir.split('/').filter(|segment| !segment.is_empty() && *segment != ".").collect();
  for segment in relative_target.split('/') {
    if segment.is_empty() || segment == "." {
      continue;
    }
    if segment == ".." {
      stack.pop();
    } else {
      stack.push(segment);
    }
  }
  stack.join("/")
}

#[must_use]
pub(crate) fn has_test_suite_dir_segment(dir_or_parent: &str) -> bool {
  dir_or_parent
    .split('/')
    .any(|segment| segment.ends_with("_test") && segment.len() > "_test".len())
}

#[must_use]
pub(crate) fn is_governed_markdown(path: &str, proofs_prefix: &str) -> bool {
  GOVERNED_MARKDOWN_ROOT_FILES.contains(&path)
    || (has_extension(path, "md")
      && (path.starts_with(proofs_prefix)
        || GOVERNED_MARKDOWN_DIRS
          .iter()
          .any(|dir| path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/')))))
}

fn normalize_binary_asset_extension(raw: &str) -> Option<&str> {
  let expected = raw.strip_prefix('.').unwrap_or(raw);
  (!expected.is_empty()).then_some(expected)
}

fn is_valid_upper_const_name(name: &str) -> bool {
  let mut chars = name.chars();
  chars.next().is_some_and(|first| first.is_ascii_uppercase())
    && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn resolve_manifest_dotted_key<'a>(
  root: &'a toml::Value,
  dotted_path: &str,
) -> Option<&'a toml::Value> {
  let mut current = root;
  for segment in dotted_path.split('.') {
    if segment.is_empty() {
      return None;
    }
    current = current.as_table()?.get(segment)?;
  }
  Some(current)
}

fn parse_policy_manifest(policy_raw: &str) -> Result<PolicyManifest, TarskiError> {
  toml::from_str(policy_raw).map_err(|error| TarskiError::Parse {
    path: RepoPath::new(DEFAULT_CONFIG_NAME),
    message: error.to_string(),
  })
}

fn parse_project_manifest(
  project_path: &RepoPath,
  raw: &str,
) -> Result<ProjectManifest, TarskiError> {
  toml::from_str(raw)
    .map_err(|error| TarskiError::Parse { path: project_path.clone(), message: error.to_string() })
}

fn default_project_manifest_path() -> RepoPath {
  RepoPath::new(DEFAULT_PROJECT_MANIFEST)
}

const fn default_use_gitignore() -> bool {
  true
}

fn default_proofs_dir() -> String {
  DEFAULT_PROOFS_DIR.to_owned()
}

fn default_proofs_prefix() -> String {
  DEFAULT_PROOFS_PREFIX.to_owned()
}

fn merge_manifests(
  policy: PolicyManifest,
  project: Option<ProjectManifest>,
) -> Result<TarskiConfig, TarskiError> {
  let policy_path = RepoPath::new(DEFAULT_CONFIG_NAME);
  let project_path = policy.general.project_manifest_path.clone();
  let project_manifest = project.unwrap_or_default();
  let naming =
    validate_and_build_naming(&policy_path, policy.naming, &project_path, project_manifest.naming)?;
  let mut topology = project_manifest.topology;
  topology.allowed_suppression_paths.extend(policy.framework_topology.allowed_suppression_paths);
  topology.checked_dir_roots.extend(policy.framework_topology.checked_dir_roots);
  topology.peer_family_dirs.extend(policy.framework_topology.peer_family_dirs);
  topology.shell_entrypoints.extend(policy.framework_topology.shell_entrypoints);

  Ok(TarskiConfig {
    general: policy.general,
    naming,
    proofs: ProofsConfig {
      dir: policy.proofs.normalized_dir(),
      prefix: policy.proofs.normalized_prefix().to_owned(),
    },
    project: project_manifest.project,
    portable_roots: policy
      .framework_topology
      .portable_roots
      .into_iter()
      .map(|p| normalize_relative_path(&p))
      .collect(),
    topology,
    targets: project_manifest.targets,
    thresholds: policy.thresholds,
    contracts: project_manifest.contracts,
  })
}

fn is_general_stem_dir(dir: &str, config: &TarskiConfig) -> bool {
  !has_test_suite_dir_segment(dir)
    && !config.topology.peer_family_dirs.contains(dir)
    && config.topology.checked_dir_roots.iter().any(|root| {
      dir.strip_prefix(root.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn logical_stem_for_filename(path: &RepoPath) -> String {
  let file_name = path.file_name();
  let base = ["_test.rs", "_test.ts", "_test.py"]
    .iter()
    .find_map(|suffix| file_name.strip_suffix(suffix))
    .unwrap_or_else(|| path.file_stem());
  base.to_owned()
}

fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
  if pattern.is_empty() {
    return path.is_empty();
  }
  if pattern[0] == "**" {
    return match_segments(&pattern[1..], path)
      || (!path.is_empty() && match_segments(pattern, &path[1..]));
  }
  if path.is_empty() {
    return false;
  }
  segment_wildcard_match(pattern[0], path[0]) && match_segments(&pattern[1..], &path[1..])
}

const fn segment_wildcard_match(pattern: &str, text: &str) -> bool {
  let p_bytes = pattern.as_bytes();
  let t_bytes = text.as_bytes();
  let (mut pattern_index, mut text_index) = (0, 0);
  let (mut star_index, mut match_index) = (None, 0);
  while text_index < t_bytes.len() {
    if pattern_index < p_bytes.len()
      && (p_bytes[pattern_index] == b'?' || p_bytes[pattern_index] == t_bytes[text_index])
    {
      pattern_index += 1;
      text_index += 1;
    } else if pattern_index < p_bytes.len() && p_bytes[pattern_index] == b'*' {
      star_index = Some(pattern_index);
      match_index = text_index;
      pattern_index += 1;
    } else if let Some(star) = star_index {
      pattern_index = star + 1;
      match_index += 1;
      text_index = match_index;
    } else {
      return false;
    }
  }
  while pattern_index < p_bytes.len() && p_bytes[pattern_index] == b'*' {
    pattern_index += 1;
  }
  pattern_index == p_bytes.len()
}

#[cfg(test)]
#[path = "config_test.rs"]
mod tests;
