//! Imperative-Shell filesystem readers, recursive repository discovery, and bounded Git I/O.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};
use std::{fs, thread};

use tarski_core::config::{
  DEFAULT_CONFIG_NAME,
  TarskiConfig,
  WaiverMap,
  load_config_from_vfs,
  load_config_with,
  load_waivers_from_vfs,
  peek_ignore_policy,
};
use tarski_core::diagnostics::{RepoPath, TarskiError, normalize_relative_path};
use tarski_core::vfs::{
  IgnorePolicy,
  RepoVfs,
  is_ignored_walk_path,
  scan_empty_dirs_on_disk,
  walk_repo_files,
};

const GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
const GIT_POLL_INITIAL: Duration = Duration::from_micros(200);
const GIT_POLL_MAX: Duration = Duration::from_millis(10);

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

pub(crate) struct LoadedRepoSnapshot {
  pub(crate) vfs: RepoVfs,
  pub(crate) config: TarskiConfig,
  pub(crate) waivers: WaiverMap,
}

pub(crate) fn load_config(repo_root: &Path) -> Result<TarskiConfig, TarskiError> {
  let policy_raw = read_utf8(&repo_root.join(DEFAULT_CONFIG_NAME))?;
  load_config_with(&policy_raw, |manifest_path| {
    let project_path = repo_root.join(manifest_path);
    if project_path.is_file() { Ok(Some(Cow::Owned(read_utf8(&project_path)?))) } else { Ok(None) }
  })
}

pub(crate) fn load_repo_snapshot(
  repo_root: &Path,
  include_empty_dirs: bool,
) -> Result<LoadedRepoSnapshot, TarskiError> {
  let ignore_policy = peek_ignore_policy_on_disk(repo_root);
  let files = discover_repo_files(repo_root, ignore_policy)?;
  let mut vfs = RepoVfs::from_disk_paths(repo_root, &files)?;
  let config = load_config_from_vfs(&vfs)?;
  let waivers = load_waivers_from_vfs(&vfs, &config.general.waivers_path)?;
  if include_empty_dirs {
    let empty_dirs = scan_empty_dirs_on_disk(
      repo_root,
      &config.topology.checked_dir_roots,
      IgnorePolicy::from_use_gitignore(config.general.use_gitignore),
    )?;
    vfs = vfs.with_empty_dirs(empty_dirs);
  }
  Ok(LoadedRepoSnapshot { vfs, config, waivers })
}

pub(crate) fn peek_ignore_policy_on_disk(repo_root: &Path) -> IgnorePolicy {
  fs::read_to_string(repo_root.join(DEFAULT_CONFIG_NAME))
    .map_or(IgnorePolicy::RespectGitignore, |raw| peek_ignore_policy(&raw))
}

pub(crate) fn discover_repo_files(
  repo_root: &Path,
  ignore_policy: IgnorePolicy,
) -> Result<Vec<RepoPath>, TarskiError> {
  if ignore_policy.uses_gitignore()
    && repo_root.join(".git").exists()
    && let Ok(git_files) = discover_via_git(repo_root)
  {
    return Ok(git_files);
  }
  walk_repo_files(repo_root, ignore_policy)
}

#[must_use]
pub(crate) fn discover_workspace_crate_names(repo_root: &Path) -> BTreeSet<String> {
  let Ok(raw_root) = read_utf8(&repo_root.join("Cargo.toml")) else {
    return BTreeSet::new();
  };
  let Ok(parsed_root) = toml::from_str::<toml::Value>(&raw_root) else {
    return BTreeSet::new();
  };
  let Some(members) = parsed_root
    .get("workspace")
    .and_then(|workspace| workspace.get("members"))
    .and_then(toml::Value::as_array)
  else {
    return BTreeSet::new();
  };

  let mut names = BTreeSet::new();
  for member in members.iter().filter_map(toml::Value::as_str) {
    let manifest = repo_root.join(normalize_relative_path(member)).join("Cargo.toml");
    if let Ok(raw_package) = read_utf8(&manifest)
      && let Ok(parsed_package) = toml::from_str::<toml::Value>(&raw_package)
      && let Some(package_name) = parsed_package
        .get("package")
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
    {
      names.insert(package_name.replace('-', "_"));
    }
  }
  names
}

pub(crate) fn read_utf8(path: &Path) -> Result<String, TarskiError> {
  fs::read_to_string(path).map_err(|source| TarskiError::Io { path: path.to_path_buf(), source })
}

pub(crate) fn read_git_blobs_at_rev(
  repo_root: &Path,
  rev: &str,
  paths: &[RepoPath],
) -> Result<BTreeMap<RepoPath, String>, TarskiError> {
  validate_git_ref(rev)?;
  let ordered: Vec<RepoPath> = paths
    .iter()
    .filter(|p| !p.as_str().contains('\n') && !p.as_str().contains('\r'))
    .cloned()
    .collect();
  if ordered.is_empty() {
    return Ok(BTreeMap::new());
  }
  let mut stdin_buffer = String::new();
  for path in &ordered {
    stdin_buffer.push_str(rev);
    stdin_buffer.push(':');
    stdin_buffer.push_str(path.as_str());
    stdin_buffer.push('\n');
  }
  let raw = run_git_raw(repo_root, &["cat-file", "--batch"], Some(stdin_buffer.as_bytes()))?;
  Ok(parse_cat_file_batch(&ordered, &raw))
}

pub(crate) fn validate_git_ref(value: &str) -> Result<(), TarskiError> {
  let valid = !value.is_empty()
    && !value.starts_with('-')
    && value.chars().all(|character| {
      character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '/' | '-' | '~' | '^')
    });
  if !valid {
    return Err(TarskiError::Config { message: format!("invalid git base reference '{value}'") });
  }
  Ok(())
}

pub(crate) fn run_git_stdout(repo_root: &Path, args: &[&str]) -> Result<String, TarskiError> {
  let stdout_bytes = run_git_raw(repo_root, args, None)?;
  Ok(String::from_utf8_lossy(&stdout_bytes).into_owned())
}

fn run_git_raw(
  repo_root: &Path,
  args: &[&str],
  stdin_data: Option<&[u8]>,
) -> Result<Vec<u8>, TarskiError> {
  let git_bin = resolve_git_binary()?;
  let mut command = Command::new(git_bin);
  for var in GIT_REPO_ENV_VARS {
    command.env_remove(var);
  }
  let stdin_config = if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() };
  let mut child = command
    .arg("-C")
    .arg(repo_root)
    .args(["-c", "core.quotePath=false"])
    .args(args)
    .stdin(stdin_config)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|error| TarskiError::Git {
      message: format!("failed to spawn git {}: {error}", args.join(" ")),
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
    let stderr_handle = scope.spawn(move || read_child_pipe_signaling(stderr_pipe, &eof_tx));
    if let Some(handle) = in_handle {
      drop(handle.join());
    }
    wait_for_pipes_eof(&eof_rx, deadline);
    let wait_result = wait_child_until(&mut child, deadline, args);
    let out_bytes = out_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    wait_result.map(|exit_status| (exit_status, out_bytes, stderr_bytes))
  })?;

  if !status.success() {
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    return Err(TarskiError::Git {
      message: format!("git {} failed: {}", args.join(" "), stderr.trim()),
    });
  }
  Ok(stdout_bytes)
}

fn resolve_git_binary() -> Result<PathBuf, TarskiError> {
  let cwd = std::env::current_dir().ok();
  let path_var = std::env::var_os("PATH").ok_or_else(|| TarskiError::Git {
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

fn find_git_in_path(path_var: &OsStr, cwd: Option<&Path>) -> Result<PathBuf, TarskiError> {
  let cwd_canon = cwd.and_then(|current| fs::canonicalize(current).ok());
  let candidates: &[&str] = if cfg!(windows) { &["git.exe", "git.cmd", "git"] } else { &["git"] };
  for dir in std::env::split_paths(path_var) {
    if !dir.is_absolute() {
      continue;
    }
    for name in candidates {
      let full = dir.join(name);
      if full.is_file() && !is_same_dir(&dir, cwd, cwd_canon.as_deref()) {
        return Ok(if cfg!(windows) { unwrap_git_for_windows_shim(full) } else { full });
      }
    }
  }
  Err(TarskiError::Git {
    message: "git executable not found in absolute PATH directories".to_owned(),
  })
}

fn unwrap_git_for_windows_shim(resolved: PathBuf) -> PathBuf {
  if let Some(command_dir) = resolved.parent()
    && command_dir.file_name().is_some_and(|name| name.eq_ignore_ascii_case("cmd"))
    && let Some(git_root) = command_dir.parent()
  {
    let direct = git_root.join("mingw64").join("bin").join("git.exe");
    if direct.is_file() {
      return direct;
    }
  }
  resolved
}

fn discover_via_git(repo_root: &Path) -> Result<Vec<RepoPath>, TarskiError> {
  let raw =
    run_git_stdout(repo_root, &["ls-files", "--cached", "--others", "--exclude-standard", "-z"])?;
  let mut paths: Vec<RepoPath> = raw
    .split('\0')
    .filter_map(|entry| RepoPath::try_new(entry).ok())
    .filter(|path| !is_ignored_walk_path(path) && repo_root.join(path).is_file())
    .collect();
  paths.sort();
  paths.dedup();
  Ok(paths)
}

fn write_child_pipe<W: Write>(pipe: Option<W>, bytes: &[u8]) {
  if let Some(mut writer) = pipe {
    drop(writer.write_all(bytes));
  }
}

fn read_child_pipe_signaling<R: Read>(pipe: Option<R>, eof_tx: &mpsc::SyncSender<()>) -> Vec<u8> {
  let mut buffer = Vec::new();
  if let Some(mut reader) = pipe {
    drop(reader.read_to_end(&mut buffer));
  }
  let _sent = eof_tx.send(());
  buffer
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
) -> Result<ExitStatus, TarskiError> {
  for _ in 0..8 {
    let polled = child.try_wait().map_err(|error| TarskiError::Git {
      message: format!("failed polling git {}: {error}", args.join(" ")),
    })?;
    if let Some(status) = polled {
      return Ok(status);
    }
    thread::yield_now();
  }

  let mut poll = GIT_POLL_INITIAL;
  loop {
    let polled = child.try_wait().map_err(|error| TarskiError::Git {
      message: format!("failed polling git {}: {error}", args.join(" ")),
    })?;
    if let Some(status) = polled {
      return Ok(status);
    }
    let now = Instant::now();
    if now >= deadline {
      drop(child.kill());
      drop(child.wait());
      return Err(TarskiError::Git {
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

fn parse_cat_file_batch(paths: &[RepoPath], raw: &[u8]) -> BTreeMap<RepoPath, String> {
  let mut blobs = BTreeMap::new();
  let mut offset = 0usize;
  for path in paths {
    let Some(newline_offset) = raw[offset..].iter().position(|&b| b == b'\n') else {
      break;
    };
    let header = String::from_utf8_lossy(&raw[offset..offset + newline_offset]);
    offset += newline_offset + 1;
    if header.trim_end().ends_with(" missing") {
      continue;
    }
    let mut parts = header.split_whitespace();
    let _oid = parts.next();
    let kind = parts.next().unwrap_or_default();
    let Some(size) = parts.next().and_then(|s| s.parse::<usize>().ok()) else {
      break;
    };
    let end = (offset + size).min(raw.len());
    if kind == "blob" {
      blobs.insert(path.clone(), String::from_utf8_lossy(&raw[offset..end]).into_owned());
    }
    offset = (end + 1).min(raw.len());
  }
  blobs
}

fn is_same_dir(candidate: &Path, cwd: Option<&Path>, cwd_canon: Option<&Path>) -> bool {
  if cwd.is_some_and(|current| current == candidate) {
    return true;
  }
  cwd_canon
    .is_some_and(|current_canon| fs::canonicalize(candidate).ok().as_deref() == Some(current_canon))
}

#[cfg(test)]
#[path = "repo_io_test.rs"]
mod tests;
