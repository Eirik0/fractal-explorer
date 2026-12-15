//! Imperative-Shell filesystem readers, recursive repository discovery, and bounded Git I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use std::{fs, thread};

use crate::config::{
  DEFAULT_CONFIG_NAME,
  LintError,
  RepoLintConfig,
  normalize_rel_path,
  parse_config,
  parse_non_py_baseline,
  parse_project_manifest_rel,
};

const GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_POLL_INITIAL: Duration = Duration::from_micros(200);
const GIT_POLL_MAX: Duration = Duration::from_millis(10);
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

const GIT_REPO_ENV_VARS: &[&str] = &[
  "GIT_ALTERNATE_OBJECT_DIRECTORIES",
  "GIT_COMMON_DIR",
  "GIT_DIR",
  "GIT_INDEX_FILE",
  "GIT_OBJECT_DIRECTORY",
  "GIT_WORK_TREE",
];

static GIT_BINARY_CACHE: Mutex<Option<CachedGitBinary>> = Mutex::new(None);

struct CachedGitBinary {
  cwd: Option<PathBuf>,
  git_bin: PathBuf,
  path_var: OsString,
}

pub(crate) fn load_config(repo_root: &Path) -> Result<RepoLintConfig, LintError> {
  let policy_raw = read_utf8(&repo_root.join(DEFAULT_CONFIG_NAME))?;
  let project_rel = parse_project_manifest_rel(&policy_raw);
  let project_path = repo_root.join(&project_rel);
  if project_path.is_file() {
    let project_raw = read_utf8(&project_path)?;
    parse_config(&policy_raw, Some((&project_rel, &project_raw)))
  } else {
    parse_config(&policy_raw, None)
  }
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
  parse_non_py_baseline(&raw, baseline_rel)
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

pub(crate) fn read_utf8(path: &Path) -> Result<String, LintError> {
  fs::read_to_string(path).map_err(|source| LintError::Io { path: path.to_path_buf(), source })
}

pub(crate) fn read_git_blobs_at_rev(
  repo_root: &Path,
  rev: &str,
  paths: &[String],
) -> Result<BTreeMap<String, String>, LintError> {
  validate_git_ref(rev)?;
  let ordered: Vec<String> =
    paths.iter().filter(|p| !p.contains('\n') && !p.contains('\r')).cloned().collect();
  if ordered.is_empty() {
    return Ok(BTreeMap::new());
  }
  let mut stdin_buf = String::new();
  for rel in &ordered {
    stdin_buf.push_str(rev);
    stdin_buf.push(':');
    stdin_buf.push_str(rel);
    stdin_buf.push('\n');
  }
  let raw = run_git_raw(repo_root, &["cat-file", "--batch"], Some(stdin_buf.as_bytes()))?;
  Ok(parse_cat_file_batch(&ordered, &raw))
}

pub(crate) fn validate_git_ref(value: &str) -> Result<(), LintError> {
  let valid = !value.is_empty()
    && !value.starts_with('-')
    && value
      .chars()
      .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '/' | '-' | '~' | '^'));
  if !valid {
    return Err(LintError::Config { message: format!("invalid git base reference '{value}'") });
  }
  Ok(())
}

pub(crate) fn run_git_stdout(repo_root: &Path, args: &[&str]) -> Result<String, LintError> {
  let stdout_bytes = run_git_raw(repo_root, args, None)?;
  Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
}

pub(crate) fn run_git_raw(
  repo_root: &Path,
  args: &[&str],
  stdin_data: Option<&[u8]>,
) -> Result<Vec<u8>, LintError> {
  let git_bin = resolve_git_binary()?;
  let mut cmd = Command::new(git_bin);
  for var in GIT_REPO_ENV_VARS {
    cmd.env_remove(var);
  }
  let stdin_cfg = if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() };
  let mut child = cmd
    .arg("-C")
    .arg(repo_root)
    .args(["-c", "core.quotePath=false"])
    .args(args)
    .stdin(stdin_cfg)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|err| LintError::Git {
      message: format!("failed to spawn git {}: {err}", args.join(" ")),
    })?;

  let deadline = Instant::now() + GIT_COMMAND_TIMEOUT;
  let stdin_pipe = child.stdin.take();
  let stdout_pipe = child.stdout.take();
  let stderr_pipe = child.stderr.take();
  let (status, stdout_bytes, stderr_bytes) = thread::scope(|scope| {
    let (eof_tx, eof_rx) = mpsc::sync_channel::<()>(2);
    let eof_tx_out = eof_tx.clone();
    let in_handle =
      stdin_data.map(|bytes| scope.spawn(move || write_child_pipe(stdin_pipe, bytes)));
    let out_handle = scope.spawn(move || read_child_pipe_signaling(stdout_pipe, &eof_tx_out));
    let err_handle = scope.spawn(move || read_child_pipe_signaling(stderr_pipe, &eof_tx));
    if let Some(handle) = in_handle {
      drop(handle.join());
    }
    wait_for_pipes_eof(&eof_rx, deadline);
    let wait_res = wait_child_until(&mut child, deadline, args);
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
  Ok(stdout_bytes)
}

fn resolve_git_binary() -> Result<PathBuf, LintError> {
  let cwd = std::env::current_dir().ok();
  let path_var = std::env::var_os("PATH").ok_or_else(|| LintError::Git {
    message: "PATH environment variable is unset; cannot locate git".to_owned(),
  })?;
  if let Ok(guard) = GIT_BINARY_CACHE.lock()
    && let Some(cached) = guard.as_ref()
    && cached.cwd == cwd
    && cached.path_var == path_var
  {
    return Ok(cached.git_bin.clone());
  }

  let resolved = find_git_in_path(&path_var, cwd.as_deref())?;
  if let Ok(mut guard) = GIT_BINARY_CACHE.lock() {
    *guard = Some(CachedGitBinary { cwd, git_bin: resolved.clone(), path_var });
  }
  Ok(resolved)
}

fn find_git_in_path(path_var: &OsStr, cwd: Option<&Path>) -> Result<PathBuf, LintError> {
  let cwd_canon = cwd.and_then(|cur| fs::canonicalize(cur).ok());
  let candidates: &[&str] = if cfg!(windows) { &["git.exe", "git.cmd", "git"] } else { &["git"] };
  for dir in std::env::split_paths(path_var) {
    if !dir.is_absolute() {
      continue;
    }
    for name in candidates {
      let full = dir.join(name);
      if full.is_file() && !is_same_directory(&dir, cwd, cwd_canon.as_deref()) {
        return Ok(if cfg!(windows) { unwrap_git_for_windows_shim(full) } else { full });
      }
    }
  }
  Err(LintError::Git {
    message: "git executable not found in absolute PATH directories".to_owned(),
  })
}

fn unwrap_git_for_windows_shim(resolved: PathBuf) -> PathBuf {
  if let Some(cmd_dir) = resolved.parent()
    && cmd_dir.file_name().is_some_and(|name| name.eq_ignore_ascii_case("cmd"))
    && let Some(git_root) = cmd_dir.parent()
  {
    let direct = git_root.join("mingw64").join("bin").join("git.exe");
    if direct.is_file() {
      return direct;
    }
  }
  resolved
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

fn write_child_pipe<W: Write>(pipe: Option<W>, bytes: &[u8]) {
  if let Some(mut writer) = pipe {
    drop(writer.write_all(bytes));
  }
}

fn read_child_pipe_signaling<R: Read>(pipe: Option<R>, eof_tx: &mpsc::SyncSender<()>) -> Vec<u8> {
  let mut buf = Vec::new();
  if let Some(mut reader) = pipe {
    drop(reader.read_to_end(&mut buf));
  }
  let _sent = eof_tx.send(());
  buf
}

fn wait_for_pipes_eof(eof_rx: &mpsc::Receiver<()>, deadline: Instant) {
  for _ in 0..2 {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() || eof_rx.recv_timeout(remaining).is_err() {
      break;
    }
  }
}

fn wait_child_until(
  child: &mut Child,
  deadline: Instant,
  args: &[&str],
) -> Result<ExitStatus, LintError> {
  for _ in 0..8 {
    let polled = child.try_wait().map_err(|err| LintError::Git {
      message: format!("failed polling git {}: {err}", args.join(" ")),
    })?;
    if let Some(status) = polled {
      return Ok(status);
    }
    thread::yield_now();
  }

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
        message: format!(
          "git {} timed out after {}s",
          args.join(" "),
          GIT_COMMAND_TIMEOUT.as_secs()
        ),
      });
    }
    thread::sleep(poll.min(deadline.saturating_duration_since(now)));
    poll = poll.saturating_mul(2).min(GIT_POLL_MAX);
  }
}

fn parse_cat_file_batch(paths: &[String], raw: &[u8]) -> BTreeMap<String, String> {
  let mut blobs = BTreeMap::new();
  let mut pos = 0usize;
  for rel in paths {
    let Some(nl_offset) = raw[pos..].iter().position(|&b| b == b'\n') else {
      break;
    };
    let header = String::from_utf8_lossy(&raw[pos..pos + nl_offset]);
    pos += nl_offset + 1;
    if header.trim_end().ends_with(" missing") {
      continue;
    }
    let mut parts = header.split_whitespace();
    let _oid = parts.next();
    let kind = parts.next().unwrap_or_default();
    let Some(size) = parts.next().and_then(|s| s.parse::<usize>().ok()) else {
      break;
    };
    let end = (pos + size).min(raw.len());
    if kind == "blob" {
      blobs.insert(rel.clone(), String::from_utf8_lossy(&raw[pos..end]).into_owned());
    }
    pos = (end + 1).min(raw.len());
  }
  blobs
}

fn is_same_directory(candidate: &Path, cwd: Option<&Path>, cwd_canon: Option<&Path>) -> bool {
  if cwd.is_some_and(|cur| cur == candidate) {
    return true;
  }
  cwd_canon.is_some_and(|cur_canon| fs::canonicalize(candidate).ok().as_deref() == Some(cur_canon))
}

#[cfg(test)]
#[path = "repo_io_test.rs"]
mod tests;
