//! In-memory and disk-backed repository snapshot (`RepoVfs`) isolating analyzers from `std::fs`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io};

use crate::diagnostics::{LintError, normalize_rel_path};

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

#[derive(Clone, Debug, Default)]
pub struct RepoVfs {
  files: BTreeMap<String, Arc<[u8]>>,
  file_list: Vec<String>,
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
    files: &[String],
    empty_dirs: Vec<String>,
  ) -> Result<Self, LintError> {
    let mut map: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
    for rel in files {
      let norm = normalize_rel_path(rel);
      if norm.is_empty() {
        continue;
      }
      let full = repo_root.join(&norm);
      let bytes = fs::read(&full).map_err(|source| LintError::Io { path: full, source })?;
      map.insert(norm, Arc::from(bytes));
    }
    Ok(Self::from_normalized(map, empty_dirs))
  }

  #[must_use]
  pub fn from_utf8_memory<I, K, V>(entries: I) -> Self
  where
    I: IntoIterator<Item = (K, V)>,
    K: Into<String>,
    V: Into<String>,
  {
    let map = entries.into_iter().map(|(k, v)| (k.into(), v.into().into_bytes())).collect();
    Self::from_memory(map)
  }

  #[must_use]
  pub fn from_memory(entries: BTreeMap<String, Vec<u8>>) -> Self {
    let mut normalized: BTreeMap<String, Arc<[u8]>> = BTreeMap::new();
    for (rel, bytes) in entries {
      let norm = normalize_rel_path(&rel);
      if !norm.is_empty() {
        normalized.insert(norm, Arc::from(bytes));
      }
    }
    Self::from_normalized(normalized, Vec::new())
  }

  #[must_use]
  pub fn with_overlay(&self, rel_path: &str, bytes: Vec<u8>) -> Self {
    let norm = normalize_rel_path(rel_path);
    if norm.is_empty() {
      return self.clone();
    }
    let mut files = self.files.clone();
    let inserted_new = files.insert(norm.clone(), Arc::from(bytes)).is_none();
    let file_list =
      if inserted_new { files.keys().cloned().collect() } else { self.file_list.clone() };
    let mut dirs = self.dirs.clone();
    if inserted_new && let Some((parent, _)) = norm.rsplit_once('/') {
      insert_dir_and_ancestors(&mut dirs, parent);
    }
    let empty_dirs: Vec<String> =
      self.empty_dirs.iter().filter(|dir| !is_same_or_ancestor_dir(dir, &norm)).cloned().collect();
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
  pub fn exists(&self, rel_path: &str) -> bool {
    self.is_file(rel_path) || self.is_dir(rel_path)
  }

  #[must_use]
  pub fn is_file(&self, rel_path: &str) -> bool {
    let norm = normalize_rel_path(rel_path);
    self.files.contains_key(&norm)
  }

  #[must_use]
  pub fn is_dir(&self, rel_path: &str) -> bool {
    let norm = normalize_rel_path(rel_path);
    let trimmed = norm.trim_end_matches('/');
    trimmed.is_empty() || self.dirs.contains(trimmed)
  }

  #[must_use]
  pub fn files(&self) -> &[String] {
    &self.file_list
  }

  #[must_use]
  pub fn read_bytes(&self, rel_path: &str) -> Option<&[u8]> {
    let norm = normalize_rel_path(rel_path);
    self.files.get(&norm).map(AsRef::as_ref)
  }

  /// Borrow a snapshot file as UTF-8 text.
  ///
  /// # Errors
  ///
  /// Returns `LintError::Io` if `rel_path` is absent or `LintError::Parse` if its bytes are not
  /// valid UTF-8.
  pub fn read_utf8(&self, rel_path: &str) -> Result<&str, LintError> {
    let norm = normalize_rel_path(rel_path);
    let Some(bytes) = self.files.get(&norm) else {
      return Err(LintError::Io {
        path: PathBuf::from(norm),
        source: io::Error::new(io::ErrorKind::NotFound, "file not present in RepoVfs snapshot"),
      });
    };
    std::str::from_utf8(bytes)
      .map_err(|err| LintError::Parse { path: norm, message: format!("invalid UTF-8: {err}") })
  }

  #[must_use]
  pub fn empty_dirs(&self) -> &[String] {
    &self.empty_dirs
  }

  fn from_normalized(files: BTreeMap<String, Arc<[u8]>>, empty_dirs: Vec<String>) -> Self {
    let file_list: Vec<String> = files.keys().cloned().collect();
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
pub fn walk_repo_files(repo_root: &Path) -> Result<Vec<String>, LintError> {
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
    .map(|d| normalize_rel_path(&d).trim_end_matches('/').to_owned())
    .filter(|d| !d.is_empty())
    .collect();
  normalized.sort();
  normalized.dedup();
  normalized
}

fn is_same_or_ancestor_dir(dir: &str, file_rel: &str) -> bool {
  file_rel == dir || file_rel.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

fn derive_ancestor_dirs(files: &[String]) -> BTreeSet<String> {
  let mut dirs = BTreeSet::new();
  for rel in files {
    if let Some((parent, _)) = rel.rsplit_once('/') {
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
    if matches!(name.as_str(), "target" | "__pycache__" | "node_modules") {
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
