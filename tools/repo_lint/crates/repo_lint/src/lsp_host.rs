//! Imperative-Shell `repo_lint lsp` host binding disk `RepoVfs` snapshots and bounded `.venv`
//! single-file `tools.py_repo_lint` subprocess invocations onto `repo_lint_lsp::server::LspServer`.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use repo_lint_core::diagnostics::{Diagnostic, LintError};
use repo_lint_core::vfs::{RepoVfs, scan_empty_dirs_on_disk};
use repo_lint_lsp::server::{ExternalPythonLinter, LspServer, VfsLoader};

use crate::repo_io::{discover_repo_files, load_config};

const MAX_PY_STDOUT_BYTES: u64 = 1024 * 1024;
const PY_TIMEOUT_POLLS: usize = 200;
const PY_POLL_INTERVAL: Duration = Duration::from_millis(10);

pub(crate) fn run_lsp_stdio(
  repo_root: &Path,
  reader: &mut dyn BufRead,
  writer: &mut dyn Write,
) -> Result<u8, LintError> {
  let mut server =
    LspServer::new(repo_root, Box::new(DiskVfsLoader), Box::new(SubprocessPythonLinter));
  server.run_stdio(reader, writer).map_err(|err| LintError::Io {
    path: PathBuf::from("lsp-stdio"),
    source: std::io::Error::other(err.to_string()),
  })
}

struct DiskVfsLoader;

impl VfsLoader for DiskVfsLoader {
  fn load_vfs(&mut self, repo_root: &Path) -> Result<RepoVfs, LintError> {
    let files = discover_repo_files(repo_root)?;
    let empty_dirs = match load_config(repo_root) {
      Ok(cfg) => scan_empty_dirs_on_disk(repo_root, &cfg.topology.checked_dir_roots)?,
      Err(LintError::Parse { .. }) => Vec::new(),
      Err(err) => return Err(err),
    };
    RepoVfs::from_disk_paths(repo_root, &files, empty_dirs)
  }
}

struct SubprocessPythonLinter;

impl ExternalPythonLinter for SubprocessPythonLinter {
  fn lint_python_file(
    &mut self,
    repo_root: &Path,
    rel_path: &str,
    source: &str,
  ) -> Vec<Diagnostic> {
    let Some(python_bin) = resolve_workspace_venv_python(repo_root) else {
      return Vec::new();
    };
    if !repo_root.join("tools").join("py_repo_lint").join("check.py").is_file() {
      return Vec::new();
    }
    run_single_file_py_lint(&python_bin, repo_root, rel_path, source)
  }
}

fn resolve_workspace_venv_python(repo_root: &Path) -> Option<PathBuf> {
  let candidate = if cfg!(windows) {
    repo_root.join(".venv").join("Scripts").join("python.exe")
  } else {
    repo_root.join(".venv").join("bin").join("python")
  };
  candidate.is_file().then_some(candidate)
}

fn run_single_file_py_lint(
  python_bin: &Path,
  repo_root: &Path,
  rel_path: &str,
  source: &str,
) -> Vec<Diagnostic> {
  let mut cmd = Command::new(python_bin);
  cmd
    .args(["-S", "-m", "tools.py_repo_lint", "check", "--root"])
    .arg(repo_root)
    .args(["--file", rel_path, "--stdin", "--format=agent-jsonl"])
    .current_dir(repo_root)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .env("NO_COLOR", "1")
    .env("PYTHONDONTWRITEBYTECODE", "1")
    .env("PYTHONUTF8", "1")
    .env_remove("GIT_DIR")
    .env_remove("GIT_INDEX_FILE")
    .env_remove("GIT_WORK_TREE")
    .env_remove("PYTHONPATH");

  let Ok(mut child) = cmd.spawn() else {
    return Vec::new();
  };
  let mut child_stdin = child.stdin.take();
  let mut child_stdout = child.stdout.take();

  let (stdout_bytes, timed_out) = thread::scope(|scope| {
    scope.spawn(move || {
      if let Some(mut stdin) = child_stdin.take() {
        drop(stdin.write_all(source.as_bytes()));
      }
    });
    let reader_handle = scope.spawn(move || {
      let mut buf = Vec::new();
      if let Some(stdout) = child_stdout.take() {
        drop(stdout.take(MAX_PY_STDOUT_BYTES).read_to_end(&mut buf));
      }
      buf
    });

    let mut finished = false;
    for _ in 0..PY_TIMEOUT_POLLS {
      match child.try_wait() {
        Ok(Some(_)) => {
          finished = true;
          break;
        }
        Ok(None) => thread::sleep(PY_POLL_INTERVAL),
        Err(_) => break,
      }
    }
    if !finished {
      drop(child.kill());
      drop(child.wait());
    }
    let collected = reader_handle.join().unwrap_or_default();
    (collected, !finished)
  });

  if timed_out {
    return Vec::new();
  }
  let Ok(raw_out) = String::from_utf8(stdout_bytes) else {
    return Vec::new();
  };
  raw_out
    .lines()
    .filter(|line| !line.trim().is_empty())
    .filter_map(|line| serde_json::from_str::<Diagnostic>(line).ok())
    .collect()
}

#[cfg(test)]
#[path = "lsp_host_test.rs"]
mod tests;
