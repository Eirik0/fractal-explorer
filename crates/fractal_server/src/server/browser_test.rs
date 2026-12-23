use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[test]
fn windows_browser_commands_uses_shell_free_rundll32_and_preserves_query_and_fragment() {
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
fn macos_browser_commands_uses_usr_bin_open() {
  let url = "http://127.0.0.1:3000/launch?token=abc&foo=bar#hash";
  let commands = macos_browser_commands(url);
  assert_eq!(
    commands,
    vec![BrowserCommand {
      program: OsString::from("/usr/bin/open"),
      args: vec![OsString::from(url)],
    }]
  );
}

#[test]
fn linux_browser_commands_resolves_absolute_path_entries_and_ignores_relative_segments() {
  let url = "http://127.0.0.1:3000/launch?token=abc";
  let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
  let root = std::env::temp_dir()
    .join(format!("fractal_explorer_browser_test_{}_{unique}", std::process::id()));
  let abs_bin_dir = root.join("usr_bin");
  let relative_trap_dir = root.join("rel_trap");
  fs::create_dir_all(&abs_bin_dir).unwrap();
  fs::create_dir_all(&relative_trap_dir).unwrap();

  let xdg_open = write_executable(&abs_bin_dir, "xdg-open");
  let wslview = write_executable(&abs_bin_dir, "wslview");
  let _trap = write_executable(&relative_trap_dir, "xdg-open");

  let path_env = std::env::join_paths([
    Path::new(""),
    Path::new("."),
    Path::new("rel_trap"),
    Path::new("./rel_trap"),
    abs_bin_dir.as_path(),
  ])
  .unwrap();

  // Headless Linux without DISPLAY/WAYLAND_DISPLAY must skip spawning xdg-open.
  let headless = LinuxBrowserEnv { path: Some(path_env.clone()), ..LinuxBrowserEnv::default() };
  assert_eq!(linux_browser_commands(url, &headless), Vec::new());

  // Relative PATH segments alone must never resolve an executable.
  let relative_only_path = std::env::join_paths([Path::new("."), Path::new("rel_trap")]).unwrap();
  let relative_x11 = LinuxBrowserEnv {
    display: Some(OsString::from(":0")),
    path: Some(relative_only_path),
    ..LinuxBrowserEnv::default()
  };
  assert_eq!(linux_browser_commands(url, &relative_x11), Vec::new());

  let x11_env = LinuxBrowserEnv {
    display: Some(OsString::from(":0")),
    path: Some(path_env.clone()),
    ..LinuxBrowserEnv::default()
  };
  assert_eq!(
    linux_browser_commands(url, &x11_env),
    vec![BrowserCommand {
      program: xdg_open.clone().into_os_string(),
      args: vec![OsString::from(url)],
    }]
  );

  let wayland_env = LinuxBrowserEnv {
    path: Some(path_env.clone()),
    wayland_display: Some(OsString::from("wayland-0")),
    ..LinuxBrowserEnv::default()
  };
  assert_eq!(
    linux_browser_commands(url, &wayland_env),
    vec![BrowserCommand { program: xdg_open.into_os_string(), args: vec![OsString::from(url)] }]
  );

  // WSL without DISPLAY resolves wslview to an absolute path and keeps host rundll32.exe fallback.
  let wsl_env = LinuxBrowserEnv {
    path: Some(path_env),
    wsl_distro: Some(OsString::from("Ubuntu")),
    ..LinuxBrowserEnv::default()
  };
  let wsl_commands = linux_browser_commands(url, &wsl_env);
  assert_eq!(wsl_commands.len(), 2);
  assert_eq!(wsl_commands[0].program, wslview.into_os_string());
  assert_eq!(wsl_commands[1].program, OsString::from("/mnt/c/Windows/System32/rundll32.exe"));

  drop(fs::remove_dir_all(&root));
}

#[test]
fn linux_browser_commands_excludes_canonical_cwd_and_non_executable_files() {
  let url = "http://127.0.0.1:3000/launch?token=abc";
  let unique = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
  let root = std::env::temp_dir()
    .join(format!("fractal_explorer_browser_cwd_test_{}_{unique}", std::process::id()));
  let abs_bin_dir = root.join("usr_bin");
  let cwd_dir = root.join("work_cwd");
  let cwd_child = cwd_dir.join("nested");
  fs::create_dir_all(&abs_bin_dir).unwrap();
  fs::create_dir_all(&cwd_child).unwrap();

  let xdg_open = write_executable(&abs_bin_dir, "xdg-open");
  let _cwd_xdg_trap = write_executable(&cwd_dir, "xdg-open");
  let _cwd_wsl_trap = write_executable(&cwd_dir, "wslview");

  let aliased_cwd = cwd_child.join("..");
  let cwd_path_env = std::env::join_paths([
    cwd_dir.as_path(),
    aliased_cwd.as_path(),
    root.join("missing_dir").as_path(),
    abs_bin_dir.as_path(),
  ])
  .unwrap();
  let cwd_x11_env = LinuxBrowserEnv {
    cwd: Some(cwd_dir),
    display: Some(OsString::from(":0")),
    path: Some(cwd_path_env),
    ..LinuxBrowserEnv::default()
  };
  assert_eq!(
    linux_browser_commands(url, &cwd_x11_env),
    vec![BrowserCommand { program: OsString::from(&xdg_open), args: vec![OsString::from(url)] }]
  );

  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt as _;
    let non_exec_dir = root.join("non_exec_bin");
    fs::create_dir_all(&non_exec_dir).unwrap();
    let non_exec_file = non_exec_dir.join("xdg-open");
    fs::write(&non_exec_file, b"#!/bin/sh\n").unwrap();
    fs::set_permissions(&non_exec_file, fs::Permissions::from_mode(0o644)).unwrap();

    let shadow_path =
      std::env::join_paths([non_exec_dir.as_path(), abs_bin_dir.as_path()]).unwrap();
    let shadow_env = LinuxBrowserEnv {
      display: Some(OsString::from(":0")),
      path: Some(shadow_path),
      ..LinuxBrowserEnv::default()
    };
    assert_eq!(
      linux_browser_commands(url, &shadow_env),
      vec![BrowserCommand { program: xdg_open.into_os_string(), args: vec![OsString::from(url)] }]
    );
  }

  drop(fs::remove_dir_all(&root));
}

fn write_executable(dir: &Path, name: &str) -> PathBuf {
  let path = dir.join(name);
  fs::write(&path, b"#!/bin/sh\n").unwrap();
  #[cfg(unix)]
  {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
  }
  path
}
