//! In-memory and disk-backed repository snapshot (`RepoVfs`) isolating analyzers from `std::fs`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io};

use crate::diagnostics::{LintError, RepoPath, canonical_rel_cow, normalize_rel_path};

pub(crate) const IGNORED_WALK_DIRS: &[&str] = &[
  ".cache",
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

#[derive(Clone, Debug, Default)]
pub struct RepoVfs {
  files: BTreeMap<RepoPath, Arc<[u8]>>,
  file_list: Vec<RepoPath>,
  dirs: BTreeSet<String>,
  empty_dirs: Vec<String>,
}

impl RepoVfs {
  /// Snapshot all non-ignored files under `repo_root` into memory.
  ///
  /// # Errors
  ///
  /// Returns `LintError::Io` when directory traversal or file reads fail.
  pub fn from_disk(repo_root: &Path) -> Result<Self, LintError> {
    let rel_files = walk_repo_files(repo_root)?;
    Self::from_disk_paths(repo_root, &rel_files, Vec::new())
  }

  /// Snapshot an explicit list of repo-relative files and pre-scanned empty directories from disk.
  ///
  /// # Errors
  ///
  /// Returns `LintError::Io` when reading any listed file fails.
  pub fn from_disk_paths(
    repo_root: &Path,
    files: &[RepoPath],
    empty_dirs: Vec<String>,
  ) -> Result<Self, LintError> {
    let mut map: BTreeMap<RepoPath, Arc<[u8]>> = BTreeMap::new();
    for path in files {
      let full = repo_root.join(path);
      let bytes = fs::read(&full).map_err(|source| LintError::Io { path: full, source })?;
      map.insert(path.clone(), Arc::from(bytes));
    }
    Ok(Self::from_normalized(map, empty_dirs))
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
    Self::from_normalized(normalized, Vec::new())
  }

  #[must_use]
  pub fn from_memory(entries: BTreeMap<String, Vec<u8>>) -> Self {
    let mut normalized: BTreeMap<RepoPath, Arc<[u8]>> = BTreeMap::new();
    for (rel, bytes) in entries {
      if let Ok(path) = RepoPath::try_new(&rel) {
        normalized.insert(path, Arc::from(bytes));
      }
    }
    Self::from_normalized(normalized, Vec::new())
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
    let empty_dirs: Vec<String> = self
      .empty_dirs
      .iter()
      .filter(|dir| !is_same_or_ancestor_dir(dir, path.as_str()))
      .cloned()
      .collect();
    Self { files, file_list, dirs, empty_dirs }
  }

  #[must_use]
  pub fn with_empty_dirs(mut self, empty_dirs: Vec<String>) -> Self {
    let normalized = normalize_empty_dirs(empty_dirs);
    for dir in &normalized {
      insert_dir_and_ancestors(&mut self.dirs, dir);
    }
    self.empty_dirs = normalized;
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
    let norm = canonical_rel_cow(raw_repo_path);
    self.files.get_key_value(norm.as_ref()).map(|(key, _)| key)
  }

  #[must_use]
  pub fn is_file(&self, path: &RepoPath) -> bool {
    self.files.contains_key(path)
  }

  #[must_use]
  pub fn is_dir(&self, raw_repo_dir: &str) -> bool {
    let norm = canonical_rel_cow(raw_repo_dir);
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
  /// Returns `LintError::Io` if `path` is absent or `LintError::Parse` if its bytes are not valid
  /// UTF-8.
  pub fn read_utf8(&self, path: &RepoPath) -> Result<&str, LintError> {
    let Some(bytes) = self.files.get(path) else {
      return Err(LintError::Io {
        path: PathBuf::from(path.as_str()),
        source: io::Error::new(io::ErrorKind::NotFound, "file not present in RepoVfs snapshot"),
      });
    };
    std::str::from_utf8(bytes).map_err(|err| LintError::Parse {
      path: path.clone(),
      message: format!("invalid UTF-8: {err}"),
    })
  }

  #[must_use]
  pub fn empty_dirs(&self) -> &[String] {
    &self.empty_dirs
  }

  #[must_use]
  pub(crate) const fn dirs(&self) -> &BTreeSet<String> {
    &self.dirs
  }

  #[must_use]
  pub(crate) fn files_with_prefix(&self, prefix: &str) -> &[RepoPath] {
    let norm = normalize_rel_path(prefix);
    if norm.is_empty() {
      return &self.file_list;
    }
    let start = self.file_list.partition_point(|path| path.as_str() < norm.as_str());
    let count =
      self.file_list[start..].partition_point(|path| path.as_str().starts_with(norm.as_str()));
    &self.file_list[start..start + count]
  }

  fn from_normalized(files: BTreeMap<RepoPath, Arc<[u8]>>, empty_dirs: Vec<String>) -> Self {
    let file_list: Vec<RepoPath> = files.keys().cloned().collect();
    let mut dirs = derive_ancestor_dirs(&file_list);
    let normalized_empty = normalize_empty_dirs(empty_dirs);
    for dir in &normalized_empty {
      insert_dir_and_ancestors(&mut dirs, dir);
    }
    Self { files, file_list, dirs, empty_dirs: normalized_empty }
  }
}

/// Recursively discover non-ignored repository files on disk in sorted POSIX order.
///
/// # Errors
///
/// Returns `LintError::Io` when directory traversal fails.
pub fn walk_repo_files(repo_root: &Path) -> Result<Vec<RepoPath>, LintError> {
  let mut rel_files = Vec::new();
  walk_dir_recursive(repo_root, repo_root, &mut rel_files)?;
  rel_files.sort();
  rel_files.dedup();
  Ok(rel_files)
}

/// Scan watched directory roots on disk for empty directories without leaking `std::fs` into
/// analyzers.
///
/// # Errors
///
/// Returns `LintError::Io` when reading any watched directory fails.
pub fn scan_empty_dirs_on_disk(
  repo_root: &Path,
  checked_dir_roots: &BTreeSet<String>,
) -> Result<Vec<String>, LintError> {
  let mut empty = Vec::new();
  for watch in checked_dir_roots {
    let root_dir = repo_root.join(watch);
    if root_dir.is_dir() {
      let _has_content = collect_empty_dirs_recursive(repo_root, &root_dir, &mut empty)?;
    }
  }
  empty.sort();
  empty.dedup();
  Ok(empty)
}

fn normalize_empty_dirs(empty_dirs: Vec<String>) -> Vec<String> {
  let mut normalized: Vec<String> = empty_dirs
    .into_iter()
    .filter_map(|d| RepoPath::try_new(&d).ok().map(|path| path.as_str().to_owned()))
    .collect();
  normalized.sort();
  normalized.dedup();
  normalized
}

fn is_same_or_ancestor_dir(dir: &str, file_rel: &str) -> bool {
  file_rel == dir || file_rel.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

fn derive_ancestor_dirs(files: &[RepoPath]) -> BTreeSet<String> {
  let mut dirs = BTreeSet::new();
  for rel in files {
    let parent = rel.parent_dir();
    if !parent.is_empty() {
      insert_dir_and_ancestors(&mut dirs, parent);
    }
  }
  dirs
}

fn insert_dir_and_ancestors(dirs: &mut BTreeSet<String>, dir: &str) {
  let mut current = dir.trim_end_matches('/');
  while !current.is_empty() {
    if !dirs.insert(current.to_owned()) {
      break;
    }
    current = current.rsplit_once('/').map_or("", |(parent, _)| parent);
  }
}

fn walk_dir_recursive(
  root: &Path,
  current: &Path,
  out: &mut Vec<RepoPath>,
) -> Result<(), LintError> {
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
      && let Ok(repo_path) = RepoPath::try_new(&rel.to_string_lossy())
    {
      out.push(repo_path);
    }
  }
  Ok(())
}

fn collect_empty_dirs_recursive(
  repo_root: &Path,
  dir: &Path,
  empty_dirs: &mut Vec<String>,
) -> Result<bool, LintError> {
  let entries =
    fs::read_dir(dir).map_err(|source| LintError::Io { path: dir.to_path_buf(), source })?;
  let mut has_any_content = false;
  let mut child_dirs = Vec::new();
  for entry in entries {
    let entry = entry.map_err(|source| LintError::Io { path: dir.to_path_buf(), source })?;
    let name = entry.file_name().to_string_lossy().into_owned();
    if IGNORED_WALK_DIRS.contains(&name.as_str()) {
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
    if collect_empty_dirs_recursive(repo_root, &sub, empty_dirs)? {
      has_any_content = true;
    }
  }
  if !has_any_content && let Ok(rel) = dir.strip_prefix(repo_root) {
    empty_dirs.push(normalize_rel_path(&rel.to_string_lossy()));
  }
  Ok(has_any_content)
}

#[cfg(test)]
#[path = "vfs_test.rs"]
mod tests;
