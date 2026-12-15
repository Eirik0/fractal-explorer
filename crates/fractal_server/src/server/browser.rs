#[cfg(any(test, not(target_os = "macos")))]
use std::ffi::OsStr;
use std::ffi::OsString;
#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
use std::path::Path;
#[cfg(any(test, not(target_os = "macos")))]
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, Eq, PartialEq)]
struct BrowserCommand {
  program: OsString,
  args: Vec<OsString>,
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
#[derive(Clone, Debug, Default)]
struct LinuxBrowserEnv {
  cwd: Option<PathBuf>,
  display: Option<OsString>,
  path: Option<OsString>,
  wayland_display: Option<OsString>,
  wsl_distro: Option<OsString>,
  wsl_interop: Option<OsString>,
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
impl LinuxBrowserEnv {
  #[cfg(not(any(target_os = "windows", target_os = "macos")))]
  fn from_process_env() -> Self {
    Self {
      cwd: std::env::current_dir().ok(),
      display: non_empty_env("DISPLAY"),
      path: non_empty_env("PATH"),
      wayland_display: non_empty_env("WAYLAND_DISPLAY"),
      wsl_distro: non_empty_env("WSL_DISTRO_NAME"),
      wsl_interop: non_empty_env("WSL_INTEROP"),
    }
  }

  const fn has_graphical_session(&self) -> bool {
    self.display.is_some() || self.wayland_display.is_some()
  }

  const fn is_wsl(&self) -> bool {
    self.wsl_distro.is_some() || self.wsl_interop.is_some()
  }
}

/// Attempts to open the local launch URL in the user's default browser without invoking a shell.
pub(crate) fn open_browser(url: &str) -> bool {
  for command in current_platform_commands(url) {
    let spawned = Command::new(&command.program)
      .args(&command.args)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .spawn();
    if let Ok(child) = spawned {
      reap_spawned_child(child);
      return true;
    }
  }
  false
}

#[cfg(unix)]
fn reap_spawned_child(mut child: std::process::Child) {
  // Reap short-lived desktop launchers without blocking server startup if a launcher stays
  // resident.
  std::thread::spawn(move || {
    drop(child.wait());
  });
}

#[cfg(not(unix))]
fn reap_spawned_child(child: std::process::Child) {
  drop(child);
}

fn current_platform_commands(url: &str) -> Vec<BrowserCommand> {
  assert!(
    url.starts_with("http://127.0.0.1:"),
    "browser launch URL must target loopback http://127.0.0.1"
  );
  assert!(
    !url.bytes().any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace()),
    "browser launch URL must not contain ASCII control characters or whitespace"
  );
  #[cfg(target_os = "windows")]
  {
    let system_root = non_empty_env("SystemRoot");
    windows_browser_commands(url, system_root.as_deref())
  }
  #[cfg(target_os = "macos")]
  {
    macos_browser_commands(url)
  }
  #[cfg(not(any(target_os = "windows", target_os = "macos")))]
  {
    linux_browser_commands(url, &LinuxBrowserEnv::from_process_env())
  }
}

#[cfg(any(test, target_os = "windows"))]
fn windows_browser_commands(url: &str, system_root: Option<&OsStr>) -> Vec<BrowserCommand> {
  // Require SystemRoot so CreateProcess never searches the working directory for an unqualified
  // rundll32.exe.
  let Some(root) = system_root else {
    return Vec::new();
  };
  let program = PathBuf::from(root).join("System32").join("rundll32.exe").into_os_string();
  vec![BrowserCommand {
    program,
    args: vec![OsString::from("url.dll,FileProtocolHandler"), OsString::from(url)],
  }]
}

#[cfg(any(test, target_os = "macos"))]
fn macos_browser_commands(url: &str) -> Vec<BrowserCommand> {
  vec![BrowserCommand { program: OsString::from("/usr/bin/open"), args: vec![OsString::from(url)] }]
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
fn linux_browser_commands(url: &str, env: &LinuxBrowserEnv) -> Vec<BrowserCommand> {
  let mut commands = Vec::new();
  if env.is_wsl() {
    if let Some(wslview) =
      resolve_executable_in_path("wslview", env.path.as_deref(), env.cwd.as_deref())
    {
      commands.push(BrowserCommand {
        program: wslview.into_os_string(),
        args: vec![OsString::from(url)],
      });
    }
    commands.push(BrowserCommand {
      program: OsString::from("/mnt/c/Windows/System32/rundll32.exe"),
      args: vec![OsString::from("url.dll,FileProtocolHandler"), OsString::from(url)],
    });
  }
  if env.has_graphical_session()
    && let Some(xdg_open) =
      resolve_executable_in_path("xdg-open", env.path.as_deref(), env.cwd.as_deref())
  {
    commands
      .push(BrowserCommand { program: xdg_open.into_os_string(), args: vec![OsString::from(url)] });
  }
  commands
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
fn resolve_executable_in_path(
  binary_name: &str,
  path_env: Option<&OsStr>,
  cwd: Option<&Path>,
) -> Option<PathBuf> {
  let raw_path = path_env?;
  let canonical_cwd = cwd.and_then(|dir| std::fs::canonicalize(dir).ok());
  for dir in std::env::split_paths(raw_path) {
    if !dir.is_absolute() {
      continue;
    }
    let Ok(canonical_dir) = std::fs::canonicalize(&dir) else {
      continue;
    };
    if canonical_cwd.as_ref() == Some(&canonical_dir) {
      continue;
    }
    let candidate = dir.join(binary_name);
    if is_executable_file(&candidate) {
      return Some(candidate);
    }
  }
  None
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
fn is_executable_file(path: &Path) -> bool {
  std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && has_execute_permission(&meta))
}

#[cfg(all(unix, any(test, not(target_os = "macos"))))]
fn has_execute_permission(meta: &std::fs::Metadata) -> bool {
  use std::os::unix::fs::PermissionsExt as _;
  meta.permissions().mode() & 0o111 != 0
}

#[cfg(all(not(unix), test))]
const fn has_execute_permission(_meta: &std::fs::Metadata) -> bool {
  true
}

#[cfg(not(target_os = "macos"))]
fn non_empty_env(name: &str) -> Option<OsString> {
  std::env::var_os(name).filter(|value| !value.is_empty())
}

#[cfg(test)]
#[path = "browser_test.rs"]
mod tests;
