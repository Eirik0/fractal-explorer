//! Imperative-Shell `tarski fix` orchestrator combining bounded in-memory fixed-point
//! convergence with atomic line-ending-preserving UTF-8 writes.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use tarski_core::CheckDomain;
use tarski_core::diagnostics::{RepoPath, TarskiError};

use crate::repo_io::{LoadedRepoSnapshot, load_repo_snapshot};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const RENAME_MAX_ATTEMPTS: usize = 5;
const RENAME_RETRY_DELAY: Duration = Duration::from_millis(15);

pub(crate) fn run_fix_domains(
  repo_root: &Path,
  domains: &BTreeSet<CheckDomain>,
  dry_run: bool,
) -> Result<Vec<RepoPath>, TarskiError> {
  let LoadedRepoSnapshot { vfs, config, waivers } =
    load_repo_snapshot(repo_root, domains.contains(&CheckDomain::Topology))?;

  let report = tarski_core::fix_vfs_domains(&vfs, &config, domains, &waivers)?;
  let modified_paths: Vec<RepoPath> = report.updated_files.keys().cloned().collect();

  if !dry_run {
    for (path, updated_text) in &report.updated_files {
      write_utf8_atomic(&repo_root.join(path), updated_text)?;
    }
  }
  Ok(modified_paths)
}

fn write_utf8_atomic(target: &Path, contents: &str) -> Result<(), TarskiError> {
  let parent = target.parent().unwrap_or_else(|| Path::new("."));
  let existing_permissions = fs::metadata(target).ok().map(|meta| meta.permissions());
  let tmp_path = next_temp_sibling_path(parent, target);

  let write_result = (|| -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp_path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    drop(file);
    if let Some(permissions) = existing_permissions {
      drop(fs::set_permissions(&tmp_path, permissions));
    }
    rename_with_windows_retry(&tmp_path, target)
  })();

  if let Err(source) = write_result {
    drop(fs::remove_file(&tmp_path));
    return Err(TarskiError::Io { path: target.to_path_buf(), source });
  }
  Ok(())
}

fn next_temp_sibling_path(parent: &Path, target: &Path) -> PathBuf {
  let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
  let pid = std::process::id();
  let stem = target.file_name().and_then(|n| n.to_str()).unwrap_or("target");
  parent.join(format!(".{stem}.tarski_tmp.{pid}.{seq}"))
}

fn rename_with_windows_retry(from: &Path, to: &Path) -> std::io::Result<()> {
  let mut last_error: Option<std::io::Error> = None;
  for attempt in 0..RENAME_MAX_ATTEMPTS {
    match fs::rename(from, to) {
      Ok(()) => return Ok(()),
      Err(error) => {
        let retryable = cfg!(windows) && error.kind() == std::io::ErrorKind::PermissionDenied;
        last_error = Some(error);
        if !retryable || attempt + 1 == RENAME_MAX_ATTEMPTS {
          break;
        }
        thread::sleep(RENAME_RETRY_DELAY);
      }
    }
  }
  Err(last_error.unwrap_or_else(|| std::io::Error::other("atomic rename failed")))
}

#[cfg(test)]
#[path = "fix_test.rs"]
mod tests;
