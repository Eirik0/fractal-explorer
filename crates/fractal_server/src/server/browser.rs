#[cfg(any(test, target_os = "windows"))]
use std::ffi::OsStr;
use std::ffi::OsString;
#[cfg(any(test, target_os = "windows"))]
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
  display: Option<OsString>,
  wayland_display: Option<OsString>,
  wsl_distro: Option<OsString>,
  wsl_interop: Option<OsString>,
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
impl LinuxBrowserEnv {
  #[cfg(not(any(target_os = "windows", target_os = "macos")))]
  fn from_process_env() -> Self {
    Self {
      display: non_empty_env("DISPLAY"),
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

#[cfg(not(target_os = "macos"))]
fn non_empty_env(name: &str) -> Option<OsString> {
  std::env::var_os(name).filter(|value| !value.is_empty())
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
    commands
      .push(BrowserCommand { program: OsString::from("wslview"), args: vec![OsString::from(url)] });
    commands.push(BrowserCommand {
      program: OsString::from("/mnt/c/Windows/System32/rundll32.exe"),
      args: vec![OsString::from("url.dll,FileProtocolHandler"), OsString::from(url)],
    });
  }
  if env.has_graphical_session() {
    commands.push(BrowserCommand {
      program: OsString::from("xdg-open"),
      args: vec![OsString::from(url)],
    });
  }
  commands
}

fn current_platform_commands(url: &str) -> Vec<BrowserCommand> {
  assert!(
    url.starts_with("http://127.0.0.1:")
      && !url.bytes().any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace()),
    "browser launch URL must be a validated loopback HTTP URL"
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

/// Attempts to open the local launch URL in the user's default browser without invoking a shell.
pub fn open_browser(url: &str) -> bool {
  for command in current_platform_commands(url) {
    let spawned = Command::new(&command.program)
      .args(&command.args)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .spawn();
    if let Ok(mut child) = spawned {
      #[cfg(unix)]
      {
        // Reap short-lived desktop launchers without blocking server startup if a launcher stays
        // resident.
        let _ = std::thread::spawn(move || {
          let _ = child.wait();
        });
      }
      #[cfg(not(unix))]
      let _ = &mut child;
      return true;
    }
  }
  false
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_windows_browser_commands_uses_shell_free_rundll32_and_preserves_query_and_fragment() {
    let url = "http://127.0.0.1:3000/launch?token=abc&mode=1#view";
    assert_eq!(windows_browser_commands(url, None), Vec::new());

    let commands = windows_browser_commands(url, Some(OsStr::new("C:\\Windows")));
    let expected_program =
      PathBuf::from("C:\\Windows").join("System32").join("rundll32.exe").into_os_string();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].program, expected_program);
    assert_eq!(
      commands[0].args,
      vec![OsString::from("url.dll,FileProtocolHandler"), OsString::from(url)]
    );
  }

  #[test]
  fn test_macos_browser_commands_uses_usr_bin_open() {
    let url = "http://127.0.0.1:3000/launch?token=abc&foo=bar#hash";
    let commands = macos_browser_commands(url);
    assert_eq!(
      commands,
      vec![BrowserCommand {
        program: OsString::from("/usr/bin/open"),
        args: vec![OsString::from(url)]
      }]
    );
  }

  #[test]
  fn test_linux_browser_commands_gates_on_display_and_handles_wsl() {
    let url = "http://127.0.0.1:3000/launch?token=abc";

    // Headless Linux without DISPLAY/WAYLAND_DISPLAY must skip spawning xdg-open.
    assert_eq!(linux_browser_commands(url, &LinuxBrowserEnv::default()), Vec::new());

    let x11_env =
      LinuxBrowserEnv { display: Some(OsString::from(":0")), ..LinuxBrowserEnv::default() };
    let x11_cmds = linux_browser_commands(url, &x11_env);
    assert_eq!(
      x11_cmds,
      vec![BrowserCommand { program: OsString::from("xdg-open"), args: vec![OsString::from(url)] }]
    );

    let wayland_env = LinuxBrowserEnv {
      wayland_display: Some(OsString::from("wayland-0")),
      ..LinuxBrowserEnv::default()
    };
    let wayland_cmds = linux_browser_commands(url, &wayland_env);
    assert_eq!(
      wayland_cmds,
      vec![BrowserCommand { program: OsString::from("xdg-open"), args: vec![OsString::from(url)] }]
    );

    // WSL without DISPLAY still falls back to wslview and host rundll32.exe without xdg-open.
    let wsl_env =
      LinuxBrowserEnv { wsl_distro: Some(OsString::from("Ubuntu")), ..LinuxBrowserEnv::default() };
    let wsl_cmds = linux_browser_commands(url, &wsl_env);
    assert_eq!(wsl_cmds.len(), 2);
    assert_eq!(wsl_cmds[0].program, OsString::from("wslview"));
    assert_eq!(wsl_cmds[1].program, OsString::from("/mnt/c/Windows/System32/rundll32.exe"));
  }
}
