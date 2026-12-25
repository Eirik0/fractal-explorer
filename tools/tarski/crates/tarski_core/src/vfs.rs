//! In-memory and disk-backed repository snapshot (`RepoVfs`) isolating analyzers from `std::fs`.

mod gitignore;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io};

pub(crate) use self::gitignore::IGNORED_WALK_DIRS;
use self::gitignore::{GitignoreMatcher, has_ignored_walk_segment};
use crate::diagnostics::{RepoPath, TarskiError, canonical_relative_cow, normalize_relative_path};

pub const GITIGNORE_FILE_NAME: &str = ".gitignore";
pub(crate) const GITIGNORE_WATCH_GLOB: &str = "**/.gitignore";

/// Explicit `.gitignore` filtering policy injected into `IgnoreMatcher::from_vfs` and disk walkers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum IgnorePolicy {
  #[default]
  RespectGitignore,
  SkipGitignore,
}

impl IgnorePolicy {
  #[must_use]
  pub const fn from_use_gitignore(use_gitignore: bool) -> Self {
    if use_gitignore { Self::RespectGitignore } else { Self::SkipGitignore }
  }

  #[must_use]
  pub const fn uses_gitignore(self) -> bool {
    matches!(self, Self::RespectGitignore)
  }
}

#[derive(Clone, Debug, Default)]
pub struct RepoVfs {
  files: BTreeMap<RepoPath, Arc<[u8]>>,
  file_list: Vec<RepoPath>,
  dirs: BTreeSet<RepoPath>,
  empty_dirs: Vec<RepoPath>,
}

impl RepoVfs {
  /// Snapshot an explicit list of repo-relative files from disk.
  ///
  /// # Errors
  ///
  /// Returns `TarskiError::Io` when reading any listed file fails.
  pub fn from_disk_paths(repo_root: &Path, files: &[RepoPath]) -> Result<Self, TarskiError> {
    let mut map: BTreeMap<RepoPath, Arc<[u8]>> = BTreeMap::new();
    for file_path in files {
      let full = repo_root.join(file_path);
      let bytes = fs::read(&full).map_err(|source| TarskiError::Io { path: full, source })?;
      map.insert(file_path.clone(), Arc::from(bytes));
    }
    Ok(Self::from_normalized(map))
  }

  #[must_use]
  pub fn from_utf8_memory<I, K, V>(entries: I) -> Self
  where
    I: IntoIterator<Item = (K, V)>,
    K: AsRef<str>,
    V: Into<String>,
  {
    let mut normalized: BTreeMap<RepoPath, Arc<[u8]>> = BTreeMap::new();
    for (key, value) in entries {
      if let Ok(path) = RepoPath::try_new(key.as_ref()) {
        normalized.insert(path, Arc::from(value.into().into_bytes()));
      }
    }
    Self::from_normalized(normalized)
  }

  #[must_use]
  pub fn with_overlay(&self, path: &RepoPath, bytes: Vec<u8>) -> Self {
    let mut files = self.files.clone();
    let inserted_new = files.insert(path.clone(), Arc::from(bytes)).is_none();
    let file_list =
      if inserted_new { files.keys().cloned().collect() } else { self.file_list.clone() };
    let mut dirs = self.dirs.clone();
    let parent = path.parent_dir();
    if inserted_new && !parent.is_empty() {
      insert_dir_and_ancestors(&mut dirs, parent);
    }
    let empty_dirs: Vec<RepoPath> = self
      .empty_dirs
      .iter()
      .filter(|dir| !is_same_or_ancestor_dir(dir.as_str(), path.as_str()))
      .cloned()
      .collect();
    Self { files, file_list, dirs, empty_dirs }
  }

  #[must_use]
  pub fn with_empty_dirs(mut self, mut empty_dirs: Vec<RepoPath>) -> Self {
    empty_dirs.sort();
    empty_dirs.dedup();
    for dir in &empty_dirs {
      if self.dirs.insert(dir.clone()) {
        insert_dir_and_ancestors(&mut self.dirs, dir.parent_dir());
      }
    }
    self.empty_dirs = empty_dirs;
    self
  }

  #[must_use]
  pub fn exists(&self, raw_repo_path: &str) -> bool {
    self.find_file(raw_repo_path).is_some() || self.is_dir(raw_repo_path)
  }

  #[must_use]
  pub fn find_file(&self, raw_repo_path: &str) -> Option<&RepoPath> {
    if raw_repo_path.ends_with('/') || raw_repo_path.ends_with('\\') {
      return None;
    }
    let norm = canonical_relative_cow(raw_repo_path);
    self.files.get_key_value(norm.as_ref()).map(|(key, _)| key)
  }

  #[must_use]
  pub fn is_file(&self, path: &RepoPath) -> bool {
    self.files.contains_key(path)
  }

  #[must_use]
  pub fn is_dir(&self, raw_repo_dir: &str) -> bool {
    let norm = canonical_relative_cow(raw_repo_dir);
    norm.is_empty() || self.dirs.contains(norm.as_ref())
  }

  #[must_use]
  pub fn files(&self) -> &[RepoPath] {
    &self.file_list
  }

  #[must_use]
  pub fn read_bytes(&self, path: &RepoPath) -> Option<&[u8]> {
    self.files.get(path).map(AsRef::as_ref)
  }

  /// Borrow a snapshot file as UTF-8 text.
  ///
  /// # Errors
  ///
  /// Returns `TarskiError::Io` if `path` is absent or `TarskiError::Parse` if its bytes are not
  /// valid UTF-8.
  pub fn read_utf8(&self, path: &RepoPath) -> Result<&str, TarskiError> {
    let Some(bytes) = self.files.get(path) else {
      return Err(TarskiError::Io {
        path: PathBuf::from(path.as_str()),
        source: io::Error::new(io::ErrorKind::NotFound, "file not present in RepoVfs snapshot"),
      });
    };
    std::str::from_utf8(bytes).map_err(|error| TarskiError::Parse {
      path: path.clone(),
      message: format!("invalid UTF-8: {error}"),
    })
  }

  #[must_use]
  pub fn empty_dirs(&self) -> &[RepoPath] {
    &self.empty_dirs
  }

  #[must_use]
  pub(crate) const fn dirs(&self) -> &BTreeSet<RepoPath> {
    &self.dirs
  }

  #[must_use]
  pub(crate) fn files_with_prefix(&self, prefix: &str) -> &[RepoPath] {
    let norm = normalize_relative_path(prefix);
    if norm.is_empty() {
      return &self.file_list;
    }
    let start = self.file_list.partition_point(|path| path.as_str() < norm.as_str());
    let count =
      self.file_list[start..].partition_point(|path| path.as_str().starts_with(norm.as_str()));
    &self.file_list[start..start + count]
  }

  fn from_normalized(files: BTreeMap<RepoPath, Arc<[u8]>>) -> Self {
    let file_list: Vec<RepoPath> = files.keys().cloned().collect();
    let dirs = derive_ancestor_dirs(&file_list);
    Self { files, file_list, dirs, empty_dirs: Vec::new() }
  }
}

/// Compiled repository `.gitignore` and `IGNORED_WALK_DIRS` matcher paired with an `IgnorePolicy`.
///
/// Decoupled from `RepoVfs` so CLI snapshots pay zero compilation overhead and transient overlays
/// never mutate ignore decisions.
#[derive(Clone, Debug, Default)]
pub struct IgnoreMatcher {
  policy: IgnorePolicy,
  matcher: Arc<GitignoreMatcher>,
}

impl IgnoreMatcher {
  /// Compile all `.gitignore` files present in `vfs` under `policy`.
  #[must_use]
  pub fn from_vfs(vfs: &RepoVfs, policy: IgnorePolicy) -> Self {
    let matcher = if policy.uses_gitignore() {
      build_gitignore_from_vfs(vfs)
    } else {
      Arc::new(GitignoreMatcher::new())
    };
    Self { policy, matcher }
  }

  /// Return the active `IgnorePolicy` with which this matcher was compiled.
  #[must_use]
  pub const fn policy(&self) -> IgnorePolicy {
    self.policy
  }

  /// Return `true` when `path` is ignored against repository snapshot `vfs`, honoring Git
  /// tracked-file precedence (files already tracked in `vfs` remain checked unless they traverse
  /// `.git` or `IGNORED_WALK_DIRS`).
  #[must_use]
  pub fn is_ignored_in(&self, vfs: &RepoVfs, path: &RepoPath) -> bool {
    is_ignored_walk_path(path) || (!vfs.is_file(path) && self.matches_rule(path))
  }

  /// Return `true` when `path` traverses `.git` or `IGNORED_WALK_DIRS`, or matches an active
  /// `.gitignore` rule (pure rule evaluation independent of snapshot membership).
  #[must_use]
  pub fn matches_rule(&self, path: &RepoPath) -> bool {
    self.matcher.is_path_ignored(path.as_str(), false)
  }
}

/// Return `true` when `path` traverses `.git` or any statically pruned `IGNORED_WALK_DIRS` segment.
#[must_use]
pub fn is_ignored_walk_path(path: &RepoPath) -> bool {
  has_ignored_walk_segment(path.as_str(), false)
}

/// Recursively discover non-ignored repository files on disk in sorted POSIX order.
///
/// # Errors
///
/// Returns `TarskiError::Io` when directory traversal fails.
pub fn walk_repo_files(
  repo_root: &Path,
  ignore_policy: IgnorePolicy,
) -> Result<Vec<RepoPath>, TarskiError> {
  let mut walk = DiskWalkContext { ignore_policy, matcher: GitignoreMatcher::new() };
  let mut repo_files = Vec::new();
  walk_dir_recursive(&mut walk, repo_root, "", &mut repo_files)?;
  repo_files.sort();
  repo_files.dedup();
  Ok(repo_files)
}

/// Scan watched directory roots on disk for empty directories without leaking `std::fs` into
/// analyzers.
///
/// # Errors
///
/// Returns `TarskiError::Io` when reading any watched directory fails.
pub fn scan_empty_dirs_on_disk(
  repo_root: &Path,
  checked_dir_roots: &BTreeSet<RepoPath>,
  ignore_policy: IgnorePolicy,
) -> Result<Vec<RepoPath>, TarskiError> {
  let use_gitignore = ignore_policy.uses_gitignore();
  let mut root_matcher = GitignoreMatcher::new();
  if use_gitignore {
    load_dir_gitignore(repo_root, "", &mut root_matcher);
  }
  let mut empty = Vec::new();
  for watch in checked_dir_roots {
    let root_dir = repo_root.join(watch);
    if !root_dir.is_dir() {
      continue;
    }
    let mut walk = DiskWalkContext { ignore_policy, matcher: root_matcher.clone() };
    if use_gitignore {
      load_ancestor_gitignores(repo_root, watch.parent_dir(), &mut walk.matcher);
    }
    if walk.matcher.is_path_ignored(watch.as_str(), true) {
      continue;
    }
    let _has_content =
      collect_empty_dirs_recursive(&mut walk, &root_dir, watch.as_str(), &mut empty)?;
  }
  empty.sort();
  empty.dedup();
  Ok(empty)
}

struct DiskWalkContext {
  ignore_policy: IgnorePolicy,
  matcher: GitignoreMatcher,
}

fn walk_dir_recursive(
  walk: &mut DiskWalkContext,
  current: &Path,
  current_relative: &str,
  out: &mut Vec<RepoPath>,
) -> Result<(), TarskiError> {
  let saved_rules = walk.matcher.rule_count();
  if walk.ignore_policy.uses_gitignore() {
    load_dir_gitignore(current, current_relative, &mut walk.matcher);
  }
  let entries = fs::read_dir(current)
    .map_err(|source| TarskiError::Io { path: current.to_path_buf(), source })?;
  let mut children: Vec<(PathBuf, fs::FileType)> = Vec::new();
  for entry in entries {
    let entry = entry.map_err(|source| TarskiError::Io { path: current.to_path_buf(), source })?;
    let path = entry.path();
    let file_type =
      entry.file_type().map_err(|source| TarskiError::Io { path: path.clone(), source })?;
    children.push((path, file_type));
  }
  children.sort_by(|left, right| left.0.cmp(&right.0));
  for (path, file_type) in children {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
      continue;
    };
    let child_relative = join_relative(current_relative, name);
    if file_type.is_dir() {
      if !walk.matcher.is_entry_ignored(&child_relative, true) {
        walk_dir_recursive(walk, &path, &child_relative, out)?;
      }
    } else if file_type.is_file()
      && !walk.matcher.is_entry_ignored(&child_relative, false)
      && let Ok(repo_path) = RepoPath::try_new(&child_relative)
    {
      out.push(repo_path);
    }
  }
  walk.matcher.truncate(saved_rules);
  Ok(())
}

fn collect_empty_dirs_recursive(
  walk: &mut DiskWalkContext,
  dir: &Path,
  current_relative: &str,
  empty_dirs: &mut Vec<RepoPath>,
) -> Result<bool, TarskiError> {
  let saved_rules = walk.matcher.rule_count();
  if walk.ignore_policy.uses_gitignore() {
    load_dir_gitignore(dir, current_relative, &mut walk.matcher);
  }
  let entries =
    fs::read_dir(dir).map_err(|source| TarskiError::Io { path: dir.to_path_buf(), source })?;
  let mut has_any_content = false;
  let mut child_dirs: Vec<(PathBuf, String)> = Vec::new();
  for entry in entries {
    let entry = entry.map_err(|source| TarskiError::Io { path: dir.to_path_buf(), source })?;
    let name = entry.file_name().to_string_lossy().into_owned();
    let child_relative = join_relative(current_relative, &name);
    let path = entry.path();
    let file_type =
      entry.file_type().map_err(|source| TarskiError::Io { path: path.clone(), source })?;
    let is_dir = file_type.is_dir();
    if walk.matcher.is_entry_ignored(&child_relative, is_dir) {
      has_any_content = true;
      continue;
    }
    if is_dir {
      child_dirs.push((path, child_relative));
    } else {
      has_any_content = true;
    }
  }
  child_dirs.sort_by(|left, right| left.0.cmp(&right.0));
  for (sub, sub_relative) in child_dirs {
    if collect_empty_dirs_recursive(walk, &sub, &sub_relative, empty_dirs)? {
      has_any_content = true;
    }
  }
  if !has_any_content && let Ok(repo_dir) = RepoPath::try_new(current_relative) {
    empty_dirs.push(repo_dir);
  }
  walk.matcher.truncate(saved_rules);
  Ok(has_any_content)
}

fn load_ancestor_gitignores(repo_root: &Path, parent_dir: &str, matcher: &mut GitignoreMatcher) {
  if parent_dir.is_empty() {
    return;
  }
  let mut prefix = String::new();
  for segment in parent_dir.split('/') {
    if !prefix.is_empty() {
      prefix.push('/');
    }
    prefix.push_str(segment);
    load_dir_gitignore(&repo_root.join(&prefix), &prefix, matcher);
  }
}

fn load_dir_gitignore(dir: &Path, relative_dir: &str, matcher: &mut GitignoreMatcher) {
  let ignore_file = dir.join(GITIGNORE_FILE_NAME);
  if ignore_file.is_file()
    && let Ok(contents) = fs::read_to_string(&ignore_file)
  {
    matcher.push_gitignore_str(relative_dir, &contents);
  }
}

fn build_gitignore_from_vfs(vfs: &RepoVfs) -> Arc<GitignoreMatcher> {
  let mut ignore_entries: Vec<&RepoPath> =
    vfs.files().iter().filter(|path| path.file_name() == GITIGNORE_FILE_NAME).collect();
  ignore_entries.sort_by_key(|path| (path.as_str().len(), path.as_str()));

  let mut matcher = GitignoreMatcher::new();
  for path in ignore_entries {
    if let Ok(contents) = vfs.read_utf8(path) {
      matcher.push_gitignore_str(path.parent_dir(), contents);
    }
  }
  Arc::new(matcher)
}

fn join_relative(parent: &str, name: &str) -> String {
  if parent.is_empty() { name.to_owned() } else { format!("{parent}/{name}") }
}

fn is_same_or_ancestor_dir(dir: &str, file_path: &str) -> bool {
  file_path == dir || file_path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

fn derive_ancestor_dirs(files: &[RepoPath]) -> BTreeSet<RepoPath> {
  let mut dirs = BTreeSet::new();
  for file_path in files {
    let parent = file_path.parent_dir();
    if !parent.is_empty() {
      insert_dir_and_ancestors(&mut dirs, parent);
    }
  }
  dirs
}

fn insert_dir_and_ancestors(dirs: &mut BTreeSet<RepoPath>, dir: &str) {
  let mut current = dir.trim_end_matches('/');
  while !current.is_empty() {
    if dirs.contains(current) {
      break;
    }
    dirs.insert(RepoPath::new(current));
    current = current.rsplit_once('/').map_or("", |(parent, _)| parent);
  }
}

#[cfg(test)]
#[path = "vfs_test.rs"]
mod tests;
