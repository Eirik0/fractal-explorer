//! Declarative `repo_lint.toml` policy + `project.toml` topology loader, diagnostics, globbing,
//! and `.txtar`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use std::{fmt, fs, thread};

use serde::{Deserialize, Serialize};

const DEFAULT_CONFIG_NAME: &str = "repo_lint.toml";
const DEFAULT_PROJECT_MANIFEST: &str = "project.toml";
const GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_POLL_INITIAL: Duration = Duration::from_micros(200);
const GIT_POLL_MAX: Duration = Duration::from_millis(10);
const PY_RULE_PREFIX: &str = "py-";
const IGNORED_WALK_DIRS: &[&str] = &[
  ".git",
  ".hypothesis",
  ".pytest_cache",
  ".ruff_cache",
  ".rumdl_cache",
  ".venv",
  "__pycache__",
  "node_modules",
  "target",
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Stratum {
  S0,
  S1,
  S2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutputFormat {
  AgentJsonl,
  Human,
}

#[derive(Debug)]
pub(crate) enum LintError {
  Config { message: String },
  Git { message: String },
  Io { path: PathBuf, source: std::io::Error },
  Parse { path: String, message: String },
}

impl fmt::Display for LintError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Config { message } | Self::Git { message } => write!(f, "{message}"),
      Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
      Self::Parse { path, message } => write!(f, "{path}: {message}"),
    }
  }
}

impl std::error::Error for LintError {}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Diagnostic {
  pub(crate) file: String,
  pub(crate) line: usize,
  pub(crate) rule: String,
  pub(crate) severity: String,
  pub(crate) message: String,
}

impl Diagnostic {
  #[must_use]
  pub(crate) fn error(
    file: impl Into<String>,
    line: usize,
    rule: &str,
    message: impl Into<String>,
  ) -> Self {
    Self {
      file: normalize_rel_path(&file.into()),
      line: line.max(1),
      rule: rule.to_owned(),
      severity: "error".to_owned(),
      message: message.into(),
    }
  }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct RepoLintConfig {
  pub(crate) general: GeneralConfig,
  pub(crate) project: ProjectIdentityConfig,
  pub(crate) portable_roots: Vec<String>,
  pub(crate) strata: StrataConfig,
  pub(crate) topology: TopologyConfig,
  pub(crate) targets: Vec<TargetSpec>,
  pub(crate) thresholds: Vec<ThresholdSpec>,
  pub(crate) contracts: Vec<ContractSpec>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct GeneralConfig {
  pub(crate) agents_md_hard_max_bytes: usize,
  pub(crate) agents_md_path: String,
  pub(crate) agents_md_soft_max_bytes: usize,
  #[serde(default)]
  pub(crate) banned_barrel_filenames: Vec<String>,
  #[serde(default)]
  pub(crate) banned_extensions: Vec<String>,
  #[serde(default)]
  pub(crate) banned_hub_stems: Vec<String>,
  pub(crate) baseline_path: String,
  pub(crate) max_directory_stems: usize,
  pub(crate) max_doc_fence_columns: usize,
  #[serde(default = "default_project_manifest_path")]
  pub(crate) project_manifest_path: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct ProjectIdentityConfig {
  #[serde(default)]
  pub(crate) banned_project_identifiers: Vec<String>,
  #[serde(default)]
  pub(crate) portable_exempt_paths: Vec<String>,
  #[serde(default)]
  pub(crate) ui_bundle_dir: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct StrataConfig {
  #[serde(default)]
  pub(crate) s0: Vec<String>,
  #[serde(default)]
  pub(crate) s1: Vec<String>,
  #[serde(default)]
  pub(crate) s2: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct TopologyConfig {
  #[serde(default)]
  pub(crate) allowed_suppression_paths: BTreeSet<String>,
  #[serde(default)]
  pub(crate) checked_dir_roots: BTreeSet<String>,
  #[serde(default)]
  pub(crate) host_packages: BTreeSet<String>,
  #[serde(default)]
  pub(crate) peer_family_dirs: BTreeSet<String>,
  #[serde(default)]
  pub(crate) production_tsconfigs: Vec<String>,
  #[serde(default)]
  pub(crate) s1_crate_allowed_deps: BTreeMap<String, BTreeSet<String>>,
  #[serde(default)]
  pub(crate) s2_smoke_tests: BTreeSet<String>,
  #[serde(default)]
  pub(crate) shell_entrypoints: BTreeSet<String>,
  #[serde(default)]
  pub(crate) zero_dep_npm_packages: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct TargetSpec {
  #[serde(default)]
  pub(crate) cargo_manifest: Option<String>,
  #[serde(default)]
  pub(crate) cargo_package: Option<String>,
  #[serde(default)]
  pub(crate) deps: Vec<String>,
  pub(crate) id: String,
  #[serde(default)]
  pub(crate) paths: Vec<String>,
  pub(crate) stratum: Stratum,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ThresholdSpec {
  pub(crate) file: String,
  pub(crate) format: String,
  pub(crate) keys: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ContractSpec {
  pub(crate) constants: Vec<String>,
  pub(crate) output: String,
  pub(crate) sources: Vec<String>,
  pub(crate) types: Vec<String>,
}

pub(crate) type WaiverSet = BTreeSet<(String, String)>;

#[derive(Clone, Debug, Default, Deserialize)]
struct FrameworkTopologyManifest {
  #[serde(default)]
  allowed_suppression_paths: BTreeSet<String>,
  #[serde(default)]
  checked_dir_roots: BTreeSet<String>,
  #[serde(default)]
  peer_family_dirs: BTreeSet<String>,
  #[serde(default)]
  portable_roots: Vec<String>,
  #[serde(default)]
  shell_entrypoints: BTreeSet<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct PolicyManifest {
  general: GeneralConfig,
  #[serde(default)]
  framework_topology: FrameworkTopologyManifest,
  #[serde(default)]
  thresholds: Vec<ThresholdSpec>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ProjectManifest {
  #[serde(default)]
  project: ProjectIdentityConfig,
  #[serde(default)]
  strata: StrataConfig,
  #[serde(default)]
  topology: TopologyConfig,
  #[serde(default)]
  targets: Vec<TargetSpec>,
  #[serde(default)]
  contracts: Vec<ContractSpec>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct BaselineDocument {
  #[serde(default)]
  entries: BTreeMap<String, BTreeSet<String>>,
}

pub(crate) const GIT_REPO_ENV_VARS: &[&str] = &[
  "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  "GIT_COMMON_DIR",
  "GIT_DIR",
  "GIT_INDEX_FILE",
  "GIT_OBJECT_DIRECTORY",
  "GIT_WORK_TREE",
];

pub(crate) fn load_config(repo_root: &Path) -> Result<RepoLintConfig, LintError> {
  let policy_path = repo_root.join(DEFAULT_CONFIG_NAME);
  let policy_raw = read_utf8(&policy_path)?;
  let policy: PolicyManifest = toml::from_str(&policy_raw).map_err(|err| LintError::Parse {
    path: DEFAULT_CONFIG_NAME.to_owned(),
    message: err.to_string(),
  })?;

  let project_rel = normalize_rel_path(&policy.general.project_manifest_path);
  let project_path = repo_root.join(&project_rel);
  let project = if project_path.is_file() {
    let project_raw = read_utf8(&project_path)?;
    Some(
      toml::from_str::<ProjectManifest>(&project_raw)
        .map_err(|err| LintError::Parse { path: project_rel, message: err.to_string() })?,
    )
  } else {
    None
  };

  Ok(merge_manifests(policy, project))
}

#[must_use]
pub(crate) fn extract_allowed_suppression_paths(raw_toml: &str) -> BTreeSet<String> {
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
        out.insert(normalize_rel_path(item));
      }
    }
  }
  out
}

#[must_use]
pub(crate) fn discover_workspace_crate_names(repo_root: &Path) -> BTreeSet<String> {
  let Ok(raw_root) = read_utf8(&repo_root.join("Cargo.toml")) else {
    return BTreeSet::new();
  };
  let Ok(parsed_root) = toml::from_str::<toml::Value>(&raw_root) else {
    return BTreeSet::new();
  };
  let Some(members) =
    parsed_root.get("workspace").and_then(|ws| ws.get("members")).and_then(toml::Value::as_array)
  else {
    return BTreeSet::new();
  };

  let mut names = BTreeSet::new();
  for member in members.iter().filter_map(toml::Value::as_str) {
    let manifest = repo_root.join(normalize_rel_path(member)).join("Cargo.toml");
    if let Ok(raw_pkg) = read_utf8(&manifest)
      && let Ok(parsed_pkg) = toml::from_str::<toml::Value>(&raw_pkg)
      && let Some(pkg_name) =
        parsed_pkg.get("package").and_then(|pkg| pkg.get("name")).and_then(toml::Value::as_str)
    {
      names.insert(pkg_name.replace('-', "_"));
    }
  }
  names
}

pub(crate) fn load_non_py_baseline(
  repo_root: &Path,
  baseline_rel: &str,
) -> Result<BTreeMap<String, BTreeSet<String>>, LintError> {
  let path = repo_root.join(baseline_rel);
  if !path.is_file() {
    return Ok(BTreeMap::new());
  }
  let raw = read_utf8(&path)?;
  let doc: BaselineDocument = serde_json::from_str(&raw)
    .map_err(|err| LintError::Parse { path: baseline_rel.to_owned(), message: err.to_string() })?;
  let mut filtered = BTreeMap::new();
  for (file, rules) in doc.entries {
    let non_py: BTreeSet<String> =
      rules.into_iter().filter(|rule| !rule.starts_with(PY_RULE_PREFIX)).collect();
    if !non_py.is_empty() {
      filtered.insert(normalize_rel_path(&file), non_py);
    }
  }
  Ok(filtered)
}

pub(crate) fn parse_baseline_waiver_set(raw_json: &str) -> Result<WaiverSet, LintError> {
  let doc: BaselineDocument = serde_json::from_str(raw_json).map_err(|err| LintError::Parse {
    path: "repo_lint_baseline.json".to_owned(),
    message: err.to_string(),
  })?;
  let mut set = BTreeSet::new();
  for (file, rules) in doc.entries {
    let norm = normalize_rel_path(&file);
    for rule in rules {
      set.insert((norm.clone(), rule));
    }
  }
  Ok(set)
}

pub(crate) fn filter_and_check_baseline(
  raw_diags: Vec<Diagnostic>,
  baseline: &BTreeMap<String, BTreeSet<String>>,
  baseline_rel: &str,
) -> Vec<Diagnostic> {
  let mut fired_by_file: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  let mut active = Vec::new();
  for diag in raw_diags {
    fired_by_file.entry(diag.file.clone()).or_default().insert(diag.rule.clone());
    let is_baselined = baseline.get(&diag.file).is_some_and(|rules| rules.contains(&diag.rule));
    if !is_baselined {
      active.push(diag);
    }
  }
  for (file, base_rules) in baseline {
    let fired = fired_by_file.get(file);
    for rule in base_rules {
      if !fired.is_some_and(|set| set.contains(rule)) {
        active.push(Diagnostic::error(
          file.clone(),
          1,
          "stale-baseline",
          format!("Stale baseline entry '{rule}' in {baseline_rel}; remove unused rule waiver."),
        ));
      }
    }
  }
  active.sort();
  active.dedup();
  active
}

pub(crate) fn discover_repo_files(repo_root: &Path) -> Result<Vec<String>, LintError> {
  if repo_root.join(".git").exists()
    && let Ok(git_files) = discover_via_git(repo_root)
  {
    return Ok(git_files);
  }
  let mut files = Vec::new();
  walk_dir_recursive(repo_root, repo_root, &mut files)?;
  files.sort();
  Ok(files)
}

pub(crate) fn read_utf8(path: &Path) -> Result<String, LintError> {
  fs::read_to_string(path).map_err(|source| LintError::Io { path: path.to_path_buf(), source })
}

pub(crate) fn run_git_stdout(repo_root: &Path, args: &[&str]) -> Result<String, LintError> {
  let git_bin = resolve_git_binary()?;
  let mut cmd = Command::new(git_bin);
  for var in GIT_REPO_ENV_VARS {
    cmd.env_remove(var);
  }
  let mut child = cmd
    .arg("-C")
    .arg(repo_root)
    .args(["-c", "core.quotePath=false"])
    .args(args)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|err| LintError::Git {
      message: format!("failed to spawn git {}: {err}", args.join(" ")),
    })?;

  let stdout_pipe = child.stdout.take();
  let stderr_pipe = child.stderr.take();
  let (status, stdout_bytes, stderr_bytes) = thread::scope(|scope| {
    let out_handle = scope.spawn(|| read_child_pipe(stdout_pipe));
    let err_handle = scope.spawn(|| read_child_pipe(stderr_pipe));
    let wait_res = wait_child_bounded(&mut child, GIT_COMMAND_TIMEOUT, args);
    let out_bytes = out_handle.join().unwrap_or_default();
    let err_bytes = err_handle.join().unwrap_or_default();
    wait_res.map(|exit_status| (exit_status, out_bytes, err_bytes))
  })?;

  if !status.success() {
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    return Err(LintError::Git {
      message: format!("git {} failed: {}", args.join(" "), stderr.trim()),
    });
  }
  Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
}

pub(crate) fn resolve_git_binary() -> Result<PathBuf, LintError> {
  let cwd = std::env::current_dir().ok();
  let cwd_canon = cwd.as_deref().and_then(|cur| fs::canonicalize(cur).ok());
  let path_var = std::env::var_os("PATH").ok_or_else(|| LintError::Git {
    message: "PATH environment variable is unset; cannot locate git".to_owned(),
  })?;
  let candidates: &[&str] = if cfg!(windows) { &["git.exe", "git.cmd", "git"] } else { &["git"] };
  for dir in std::env::split_paths(&path_var) {
    if !dir.is_absolute() || is_same_directory(&dir, cwd.as_deref(), cwd_canon.as_deref()) {
      continue;
    }
    for name in candidates {
      let full = dir.join(name);
      if full.is_file() {
        return Ok(full);
      }
    }
  }
  Err(LintError::Git {
    message: "git executable not found in absolute PATH directories".to_owned(),
  })
}

#[must_use]
pub(crate) fn classify_stratum(strata: &StrataConfig, rel_path: &str) -> Option<Stratum> {
  let norm = normalize_rel_path(rel_path);
  if strata.s2.iter().any(|pat| glob_matches(pat, &norm)) {
    return Some(Stratum::S2);
  }
  if strata.s0.iter().any(|pat| glob_matches(pat, &norm)) {
    return Some(Stratum::S0);
  }
  if strata.s1.iter().any(|pat| glob_matches(pat, &norm)) {
    return Some(Stratum::S1);
  }
  None
}

#[must_use]
pub(crate) fn glob_matches(pattern: &str, path: &str) -> bool {
  let pattern_parts: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
  let target_parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
  match_segments(&pattern_parts, &target_parts)
}

#[must_use]
pub(crate) fn normalize_rel_path(raw: &str) -> String {
  let replaced = raw.replace('\\', "/");
  let trimmed = replaced.strip_prefix("./").unwrap_or(&replaced);
  trimmed.trim_start_matches('/').to_owned()
}

#[must_use]
pub(crate) fn has_ext(path: &str, expected: &str) -> bool {
  Path::new(path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case(expected))
}

#[must_use]
pub(crate) fn line_number_at_offset(source: &str, byte_offset: usize) -> usize {
  let clamped = byte_offset.min(source.len());
  source[..clamped].matches('\n').count() + 1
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
pub(crate) fn item_is_cfg_test(item: &syn::Item) -> bool {
  match item {
    syn::Item::Const(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Enum(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Fn(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Impl(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Mod(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Static(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Struct(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Trait(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Type(i) => has_cfg_test_attrs(&i.attrs),
    syn::Item::Use(i) => has_cfg_test_attrs(&i.attrs),
    _ => false,
  }
}

#[must_use]
pub(crate) fn has_cfg_test_attrs(attrs: &[syn::Attribute]) -> bool {
  attrs.iter().any(|attr| {
    attr.path().is_ident("cfg")
      && attr
        .meta
        .require_list()
        .is_ok_and(|list| list.tokens.to_string().replace(' ', "") == "test")
  })
}

pub(crate) fn insert_undirected_pair(
  pairs: &mut BTreeSet<(String, String)>,
  left: &str,
  right: &str,
) {
  if left != right {
    if left < right {
      pairs.insert((left.to_owned(), right.to_owned()));
    } else {
      pairs.insert((right.to_owned(), left.to_owned()));
    }
  }
}

#[must_use]
pub(crate) fn collect_directory_stems(
  files: &[String],
  cfg: &RepoLintConfig,
) -> BTreeMap<String, BTreeSet<String>> {
  let mut stems_by_dir: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
  for rel in files {
    if let Some((dir, file_name)) = rel.rsplit_once('/')
      && is_general_stem_dir(dir, cfg)
    {
      stems_by_dir.entry(dir.to_owned()).or_default().insert(logical_stem_for_filename(file_name));
    }
  }
  stems_by_dir
}

#[must_use]
pub(crate) fn strip_jsonc_comments(raw: &str) -> String {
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

#[cfg(test)]
#[must_use]
pub(crate) fn parse_txtar(archive: &str) -> BTreeMap<String, String> {
  let mut files = BTreeMap::new();
  let mut current_name: Option<String> = None;
  let mut current_lines: Vec<&str> = Vec::new();
  for line in archive.lines() {
    if let Some(name) = parse_txtar_header(line) {
      if let Some(prev_name) = current_name.take() {
        files.insert(prev_name, format_txtar_body(&current_lines));
        current_lines.clear();
      }
      current_name = Some(normalize_rel_path(name));
    } else if current_name.is_some() {
      current_lines.push(line);
    }
  }
  if let Some(last_name) = current_name {
    files.insert(last_name, format_txtar_body(&current_lines));
  }
  files
}

fn default_project_manifest_path() -> String {
  DEFAULT_PROJECT_MANIFEST.to_owned()
}

fn merge_manifests(policy: PolicyManifest, project: Option<ProjectManifest>) -> RepoLintConfig {
  let proj = project.unwrap_or_default();
  let mut topology = normalize_topology(proj.topology);
  extend_norm_set(
    &mut topology.allowed_suppression_paths,
    policy.framework_topology.allowed_suppression_paths,
  );
  extend_trimmed_roots(
    &mut topology.checked_dir_roots,
    policy.framework_topology.checked_dir_roots,
  );
  extend_trimmed_roots(&mut topology.peer_family_dirs, policy.framework_topology.peer_family_dirs);
  extend_norm_set(&mut topology.shell_entrypoints, policy.framework_topology.shell_entrypoints);

  RepoLintConfig {
    general: policy.general,
    project: proj.project,
    portable_roots: policy
      .framework_topology
      .portable_roots
      .into_iter()
      .map(|p| normalize_rel_path(&p))
      .collect(),
    strata: proj.strata,
    topology,
    targets: proj.targets,
    thresholds: policy.thresholds,
    contracts: proj.contracts,
  }
}

fn normalize_topology(raw: TopologyConfig) -> TopologyConfig {
  let mut allowed_suppression_paths = BTreeSet::new();
  extend_norm_set(&mut allowed_suppression_paths, raw.allowed_suppression_paths);

  let mut checked_dir_roots = BTreeSet::new();
  extend_trimmed_roots(&mut checked_dir_roots, raw.checked_dir_roots);

  let mut host_packages = BTreeSet::new();
  extend_trimmed_roots(&mut host_packages, raw.host_packages);

  let mut peer_family_dirs = BTreeSet::new();
  extend_trimmed_roots(&mut peer_family_dirs, raw.peer_family_dirs);

  let mut s2_smoke_tests = BTreeSet::new();
  extend_norm_set(&mut s2_smoke_tests, raw.s2_smoke_tests);

  let mut shell_entrypoints = BTreeSet::new();
  extend_norm_set(&mut shell_entrypoints, raw.shell_entrypoints);

  TopologyConfig {
    allowed_suppression_paths,
    checked_dir_roots,
    host_packages,
    peer_family_dirs,
    production_tsconfigs: raw
      .production_tsconfigs
      .into_iter()
      .map(|p| normalize_rel_path(&p))
      .collect(),
    s1_crate_allowed_deps: raw.s1_crate_allowed_deps,
    s2_smoke_tests,
    shell_entrypoints,
    zero_dep_npm_packages: raw
      .zero_dep_npm_packages
      .into_iter()
      .map(|p| normalize_rel_path(&p))
      .collect(),
  }
}

fn extend_norm_set(dest: &mut BTreeSet<String>, items: impl IntoIterator<Item = String>) {
  for item in items {
    dest.insert(normalize_rel_path(&item));
  }
}

fn extend_trimmed_roots(dest: &mut BTreeSet<String>, items: impl IntoIterator<Item = String>) {
  for item in items {
    let norm = normalize_rel_path(&item);
    let trimmed = norm.trim_end_matches('/').to_owned();
    if !trimmed.is_empty() {
      dest.insert(trimmed);
    }
  }
}

fn is_general_stem_dir(dir: &str, cfg: &RepoLintConfig) -> bool {
  !dir.is_empty()
    && !cfg.topology.peer_family_dirs.contains(dir)
    && cfg
      .topology
      .checked_dir_roots
      .iter()
      .any(|root| dir == root || dir.starts_with(&format!("{root}/")))
}

fn logical_stem_for_filename(file_name: &str) -> String {
  let base = ["_test.rs", "_test.ts", ".test.ts", "_test.py"]
    .iter()
    .find_map(|suffix| file_name.strip_suffix(suffix))
    .unwrap_or_else(|| {
      Path::new(file_name).file_stem().and_then(|s| s.to_str()).unwrap_or(file_name)
    });
  base.to_owned()
}

fn discover_via_git(repo_root: &Path) -> Result<Vec<String>, LintError> {
  let raw =
    run_git_stdout(repo_root, &["ls-files", "--cached", "--others", "--exclude-standard", "-z"])?;
  let mut paths: Vec<String> = raw
    .split('\0')
    .filter(|entry| !entry.is_empty())
    .map(normalize_rel_path)
    .filter(|rel| repo_root.join(rel).is_file())
    .collect();
  paths.sort();
  paths.dedup();
  Ok(paths)
}

fn walk_dir_recursive(root: &Path, current: &Path, out: &mut Vec<String>) -> Result<(), LintError> {
  let entries = fs::read_dir(current)
    .map_err(|source| LintError::Io { path: current.to_path_buf(), source })?;
  let mut children: Vec<PathBuf> = Vec::new();
  for entry in entries {
    let entry = entry.map_err(|source| LintError::Io { path: current.to_path_buf(), source })?;
    children.push(entry.path());
  }
  children.sort();
  for path in children {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
      continue;
    };
    if path.is_dir() {
      if !IGNORED_WALK_DIRS.contains(&name) {
        walk_dir_recursive(root, &path, out)?;
      }
    } else if path.is_file()
      && let Ok(rel) = path.strip_prefix(root)
    {
      out.push(normalize_rel_path(&rel.to_string_lossy()));
    }
  }
  Ok(())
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

fn read_child_pipe<R: Read>(pipe: Option<R>) -> Vec<u8> {
  let mut buf = Vec::new();
  if let Some(mut reader) = pipe {
    drop(reader.read_to_end(&mut buf));
  }
  buf
}

fn wait_child_bounded(
  child: &mut Child,
  timeout: Duration,
  args: &[&str],
) -> Result<ExitStatus, LintError> {
  let deadline = Instant::now() + timeout;
  let mut poll = GIT_POLL_INITIAL;
  loop {
    let polled = child.try_wait().map_err(|err| LintError::Git {
      message: format!("failed polling git {}: {err}", args.join(" ")),
    })?;
    if let Some(status) = polled {
      return Ok(status);
    }
    let now = Instant::now();
    if now >= deadline {
      drop(child.kill());
      drop(child.wait());
      return Err(LintError::Git {
        message: format!("git {} timed out after {}s", args.join(" "), timeout.as_secs()),
      });
    }
    thread::sleep(poll.min(deadline.saturating_duration_since(now)));
    poll = poll.saturating_mul(2).min(GIT_POLL_MAX);
  }
}

fn is_same_directory(candidate: &Path, cwd: Option<&Path>, cwd_canon: Option<&Path>) -> bool {
  if cwd.is_some_and(|cur| cur == candidate) {
    return true;
  }
  cwd_canon.is_some_and(|cur_canon| fs::canonicalize(candidate).ok().as_deref() == Some(cur_canon))
}

#[cfg(test)]
fn parse_txtar_header(line: &str) -> Option<&str> {
  let inner = line.strip_prefix("-- ")?.strip_suffix(" --")?.trim();
  (!inner.is_empty()).then_some(inner)
}

#[cfg(test)]
fn format_txtar_body(lines: &[&str]) -> String {
  if lines.is_empty() {
    return String::new();
  }
  let mut joined = lines.join("\n");
  joined.push('\n');
  joined
}

#[cfg(test)]
#[path = "config_test.rs"]
mod tests;
