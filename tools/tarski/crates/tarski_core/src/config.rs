//! Declarative `tarski.toml` policy, `project.toml` Target-DAG, rule waiver filtering,
//! stratum classification, and POSIX globbing.

mod waivers;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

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
  LintError,
  RepoPath,
  canonical_rel_cow,
  normalize_rel_path,
  posix_extension,
  posix_file_name,
};
use crate::vfs::RepoVfs;

pub const DEFAULT_CONFIG_NAME: &str = "tarski.toml";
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
    let norm = normalize_rel_path(&self.dir);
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
  pub max_directory_stems: usize,
  pub max_doc_fence_columns: usize,
  #[serde(default)]
  pub max_file_bytes: Option<usize>,
  #[serde(default)]
  pub max_file_lines: Option<usize>,
  #[serde(default = "default_project_manifest_path")]
  pub project_manifest_path: RepoPath,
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
      max_directory_stems: 0,
      max_doc_fence_columns: 0,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: default_project_manifest_path(),
      waivers_path: RepoPath::new(DEFAULT_WAIVERS_PATH),
    }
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
  pub constants: Vec<String>,
  pub output: RepoPath,
  pub sources: Vec<RepoPath>,
  pub types: Vec<String>,
}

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
  proofs: ProofsConfig,
  #[serde(default)]
  thresholds: Vec<ThresholdSpec>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ProjectManifest {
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
/// Returns `LintError` when a manifest cannot be read as UTF-8 or parsed as TOML.
pub fn load_config_from_vfs(vfs: &RepoVfs) -> Result<TarskiConfig, LintError> {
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
/// Returns `LintError` when either manifest fails loading or TOML deserialization.
pub fn load_config_with<'a, F>(
  policy_raw: &str,
  mut load_project: F,
) -> Result<TarskiConfig, LintError>
where
  F: FnMut(&RepoPath) -> Result<Option<Cow<'a, str>>, LintError>,
{
  let policy = parse_policy_manifest(policy_raw)?;
  let project = match load_project(&policy.general.project_manifest_path)? {
    Some(raw) => Some(parse_project_manifest(&policy.general.project_manifest_path, &raw)?),
    None => None,
  };
  Ok(merge_manifests(policy, project))
}

/// Parse `tarski.toml` policy text and optional `project.toml` manifest text.
///
/// # Errors
///
/// Returns `LintError::Parse` when either TOML document fails deserialization.
pub fn parse_config(
  policy_raw: &str,
  project_raw: Option<(&RepoPath, &str)>,
) -> Result<TarskiConfig, LintError> {
  let policy = parse_policy_manifest(policy_raw)?;
  let project = match project_raw {
    Some((project_path, raw)) => Some(parse_project_manifest(project_path, raw)?),
    None => None,
  };
  Ok(merge_manifests(policy, project))
}

#[must_use]
pub fn extract_allowed_suppression_paths(raw_toml: &str) -> BTreeSet<RepoPath> {
  let Ok(parsed) = toml::from_str::<toml::Value>(raw_toml) else {
    return BTreeSet::new();
  };
  let mut out = BTreeSet::new();
  for section in ["framework_topology", "topology"] {
    if let Some(arr) = parsed
      .get(section)
      .and_then(|sec| sec.get("allowed_suppression_paths"))
      .and_then(toml::Value::as_array)
    {
      for item in arr.iter().filter_map(toml::Value::as_str) {
        if let Ok(path) = RepoPath::try_new(item) {
          out.insert(path);
        }
      }
    }
  }
  out
}

#[must_use]
pub fn classify_stratum(targets: &[TargetSpec], rel_path: &str) -> Option<Stratum> {
  let norm = canonical_rel_cow(rel_path);
  [Stratum::S2, Stratum::S0, Stratum::S1].into_iter().find(|&stratum| {
    targets.iter().any(|target| target.stratum == stratum && target_matches_path(target, &norm))
  })
}

#[must_use]
pub fn has_ext(path: &str, expected: &str) -> bool {
  posix_extension(posix_file_name(path)).is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}

#[must_use]
pub fn collect_directory_stems(
  files: &[RepoPath],
  cfg: &TarskiConfig,
) -> BTreeMap<RepoPath, BTreeSet<String>> {
  let mut stems_by_dir: BTreeMap<RepoPath, BTreeSet<String>> = BTreeMap::new();
  for rel in files {
    let dir = rel.parent_dir();
    if !dir.is_empty() && is_general_stem_dir(dir, cfg) {
      let stem = logical_stem_for_filename(rel);
      if let Some(stems) = stems_by_dir.get_mut(dir) {
        stems.insert(stem);
      } else {
        stems_by_dir.insert(RepoPath::new(dir), BTreeSet::from([stem]));
      }
    }
  }
  stems_by_dir
}

#[must_use]
pub fn strip_jsonc_comments(raw: &str) -> String {
  let mut out = String::with_capacity(raw.len());
  let mut idx = 0;
  let mut in_string = false;
  while idx < raw.len() {
    let tail = &raw[idx..];
    if in_string {
      let mut chars = tail.chars();
      let Some(ch) = chars.next() else {
        break;
      };
      out.push(ch);
      idx += ch.len_utf8();
      if ch == '\\'
        && let Some(escaped) = chars.next()
      {
        out.push(escaped);
        idx += escaped.len_utf8();
      } else if ch == '"' {
        in_string = false;
      }
    } else if tail.starts_with('"') {
      in_string = true;
      out.push('"');
      idx += 1;
    } else if tail.starts_with("//") {
      idx += 2;
      while idx < raw.len() && !matches!(raw.as_bytes()[idx], b'\n' | b'\r') {
        idx += 1;
      }
    } else if tail.starts_with("/*") {
      let after_open = &raw[idx + 2..];
      if let Some(close_rel) = after_open.find("*/") {
        for ch in after_open[..close_rel].chars() {
          if ch == '\n' {
            out.push('\n');
          }
        }
        idx += 2 + close_rel + 2;
      } else {
        break;
      }
    } else {
      let ch = tail.chars().next().unwrap_or('\0');
      out.push(ch);
      idx += ch.len_utf8().max(1);
    }
  }
  out
}

#[must_use]
pub(crate) fn target_matches_path(target: &TargetSpec, rel_path: &str) -> bool {
  let norm = canonical_rel_cow(rel_path);
  target.paths.iter().any(|pat| glob_matches(pat, &norm))
    && !target.exclude_paths.iter().any(|pat| glob_matches(pat, &norm))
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
pub(crate) fn resolve_posix_join(parent_dir: &str, rel_target: &str) -> String {
  let mut stack: Vec<&str> =
    parent_dir.split('/').filter(|seg| !seg.is_empty() && *seg != ".").collect();
  for seg in rel_target.split('/') {
    if seg.is_empty() || seg == "." {
      continue;
    }
    if seg == ".." {
      stack.pop();
    } else {
      stack.push(seg);
    }
  }
  stack.join("/")
}

#[must_use]
pub(crate) fn has_test_suite_dir_segment(dir_or_parent: &str) -> bool {
  dir_or_parent.split('/').any(|seg| seg.ends_with("_test") && seg.len() > "_test".len())
}

#[must_use]
pub(crate) fn is_governed_markdown(rel: &str, proofs_prefix: &str) -> bool {
  GOVERNED_MARKDOWN_ROOT_FILES.contains(&rel)
    || (has_ext(rel, "md")
      && (rel.starts_with(proofs_prefix)
        || GOVERNED_MARKDOWN_DIRS
          .iter()
          .any(|dir| rel.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/')))))
}

fn parse_policy_manifest(policy_raw: &str) -> Result<PolicyManifest, LintError> {
  toml::from_str(policy_raw).map_err(|err| LintError::Parse {
    path: RepoPath::new(DEFAULT_CONFIG_NAME),
    message: err.to_string(),
  })
}

fn parse_project_manifest(
  project_path: &RepoPath,
  raw: &str,
) -> Result<ProjectManifest, LintError> {
  toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: project_path.clone(), message: err.to_string() })
}

fn default_project_manifest_path() -> RepoPath {
  RepoPath::new(DEFAULT_PROJECT_MANIFEST)
}

fn default_proofs_dir() -> String {
  DEFAULT_PROOFS_DIR.to_owned()
}

fn default_proofs_prefix() -> String {
  DEFAULT_PROOFS_PREFIX.to_owned()
}

fn merge_manifests(policy: PolicyManifest, project: Option<ProjectManifest>) -> TarskiConfig {
  let proj = project.unwrap_or_default();
  let mut topology = proj.topology;
  topology.allowed_suppression_paths.extend(policy.framework_topology.allowed_suppression_paths);
  topology.checked_dir_roots.extend(policy.framework_topology.checked_dir_roots);
  topology.peer_family_dirs.extend(policy.framework_topology.peer_family_dirs);
  topology.shell_entrypoints.extend(policy.framework_topology.shell_entrypoints);

  TarskiConfig {
    general: policy.general,
    proofs: ProofsConfig {
      dir: policy.proofs.normalized_dir(),
      prefix: policy.proofs.normalized_prefix().to_owned(),
    },
    project: proj.project,
    portable_roots: policy
      .framework_topology
      .portable_roots
      .into_iter()
      .map(|p| normalize_rel_path(&p))
      .collect(),
    topology,
    targets: proj.targets,
    thresholds: policy.thresholds,
    contracts: proj.contracts,
  }
}

fn is_general_stem_dir(dir: &str, cfg: &TarskiConfig) -> bool {
  !has_test_suite_dir_segment(dir)
    && !cfg.topology.peer_family_dirs.contains(dir)
    && cfg.topology.checked_dir_roots.iter().any(|root| {
      dir.strip_prefix(root.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn logical_stem_for_filename(rel: &RepoPath) -> String {
  let file_name = rel.file_name();
  let base = ["_test.rs", "_test.ts", "_test.py"]
    .iter()
    .find_map(|suffix| file_name.strip_suffix(suffix))
    .unwrap_or_else(|| rel.file_stem());
  base.to_owned()
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
  if pat.is_empty() {
    return path.is_empty();
  }
  if pat[0] == "**" {
    return match_segments(&pat[1..], path)
      || (!path.is_empty() && match_segments(pat, &path[1..]));
  }
  if path.is_empty() {
    return false;
  }
  segment_wildcard_match(pat[0], path[0]) && match_segments(&pat[1..], &path[1..])
}

const fn segment_wildcard_match(pat: &str, text: &str) -> bool {
  let p_bytes = pat.as_bytes();
  let t_bytes = text.as_bytes();
  let (mut p_idx, mut t_idx) = (0, 0);
  let (mut star_idx, mut match_idx) = (None, 0);
  while t_idx < t_bytes.len() {
    if p_idx < p_bytes.len() && (p_bytes[p_idx] == b'?' || p_bytes[p_idx] == t_bytes[t_idx]) {
      p_idx += 1;
      t_idx += 1;
    } else if p_idx < p_bytes.len() && p_bytes[p_idx] == b'*' {
      star_idx = Some(p_idx);
      match_idx = t_idx;
      p_idx += 1;
    } else if let Some(star) = star_idx {
      p_idx = star + 1;
      match_idx += 1;
      t_idx = match_idx;
    } else {
      return false;
    }
  }
  while p_idx < p_bytes.len() && p_bytes[p_idx] == b'*' {
    p_idx += 1;
  }
  p_idx == p_bytes.len()
}

#[cfg(test)]
#[path = "config_test.rs"]
mod tests;
