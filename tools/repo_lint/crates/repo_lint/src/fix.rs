//! Imperative-Shell `repo_lint fix` orchestrator combining bounded in-memory fixed-point
//! convergence with atomic line-ending-preserving UTF-8 writes.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use repo_lint_core::CheckDomain;
use repo_lint_core::diagnostics::LintError;
use repo_lint_core::vfs::{RepoVfs, scan_empty_dirs_on_disk};

use crate::repo_io::{discover_repo_files, load_config, load_non_py_baseline};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const RENAME_MAX_ATTEMPTS: usize = 5;
const RENAME_RETRY_DELAY: Duration = Duration::from_millis(15);

pub(crate) fn run_fix_domains(
  repo_root: &Path,
  domains: &BTreeSet<CheckDomain>,
  dry_run: bool,
) -> Result<Vec<String>, LintError> {
  let cfg = load_config(repo_root)?;
  let baseline = load_non_py_baseline(repo_root, &cfg.general.baseline_path)?;
  let files = discover_repo_files(repo_root)?;
  let empty_dirs = if domains.contains(&CheckDomain::Topology) {
    scan_empty_dirs_on_disk(repo_root, &cfg.topology.checked_dir_roots)?
  } else {
    Vec::new()
  };
  let vfs = RepoVfs::from_disk_paths(repo_root, &files, empty_dirs)?;

  let report = repo_lint_core::fix_vfs_domains(&vfs, &cfg, domains, &baseline)?;
  let modified_paths: Vec<String> = report.updated_files.keys().cloned().collect();

  if !dry_run {
    for (rel_path, updated_text) in &report.updated_files {
      write_utf8_atomic(&repo_root.join(rel_path), updated_text)?;
    }
  }
  Ok(modified_paths)
}

fn write_utf8_atomic(target: &Path, contents: &str) -> Result<(), LintError> {
  let parent = target.parent().unwrap_or_else(|| Path::new("."));
  let existing_perms = fs::metadata(target).ok().map(|meta| meta.permissions());
  let tmp_path = next_temp_sibling_path(parent, target);

  let write_res = (|| -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp_path)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    drop(file);
    if let Some(perms) = existing_perms {
      drop(fs::set_permissions(&tmp_path, perms));
    }
    rename_with_windows_retry(&tmp_path, target)
  })();

  if let Err(source) = write_res {
    drop(fs::remove_file(&tmp_path));
    return Err(LintError::Io { path: target.to_path_buf(), source });
  }
  Ok(())
}

fn next_temp_sibling_path(parent: &Path, target: &Path) -> PathBuf {
  let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
  let pid = std::process::id();
  let stem = target.file_name().and_then(|n| n.to_str()).unwrap_or("target");
  parent.join(format!(".{stem}.repo_lint_tmp.{pid}.{seq}"))
}

fn rename_with_windows_retry(from: &Path, to: &Path) -> std::io::Result<()> {
  let mut last_err: Option<std::io::Error> = None;
  for attempt in 0..RENAME_MAX_ATTEMPTS {
    match fs::rename(from, to) {
      Ok(()) => return Ok(()),
      Err(err) => {
        let retryable = cfg!(windows) && err.kind() == std::io::ErrorKind::PermissionDenied;
        last_err = Some(err);
        if !retryable || attempt + 1 == RENAME_MAX_ATTEMPTS {
          break;
        }
        thread::sleep(RENAME_RETRY_DELAY);
      }
    }
  }
  Err(last_err.unwrap_or_else(|| std::io::Error::other("atomic rename failed")))
}

#[cfg(test)]
#[path = "fix_test.rs"]
mod tests;
