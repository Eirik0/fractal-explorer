use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::auth::{HEALTH_TOKEN_HEADER_NAME, ServerAuth, is_valid_token};
use super::cli::ServerCliOptions;

const DEFAULT_PORT: u16 = 3000;

const APP_DIR_NAME: &str = "fractal-explorer";
const LOCK_FILE_NAME: &str = "instance.lock";
const METADATA_FILE_NAME: &str = "instance.json";
const HANDOFF_RETRY_ATTEMPTS: usize = 12;
const HANDOFF_RETRY_DELAY: Duration = Duration::from_millis(50);
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_HEALTH_RESPONSE_BYTES: usize = 8 * 1024;
const METADATA_IO_RETRIES: usize = 5;
const METADATA_IO_RETRY_DELAY: Duration = Duration::from_millis(10);

#[derive(Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HealthResponse {
  pub(crate) launch_url: String,
}

impl fmt::Debug for HealthResponse {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("HealthResponse").field("launch_url", &"<redacted>").finish()
  }
}

#[derive(Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstanceMetadata {
  port: u16,
  health_token: String,
}

impl fmt::Debug for InstanceMetadata {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("InstanceMetadata")
      .field("port", &self.port)
      .field("health_token", &"<redacted>")
      .finish()
  }
}

#[derive(Debug)]
#[must_use]
pub(crate) struct InstanceLockGuard {
  _lock_file: File,
  metadata_path: PathBuf,
}

impl Drop for InstanceLockGuard {
  fn drop(&mut self) {
    // Delete sibling metadata while _lock_file still holds the exclusive OS lock.
    drop(fs::remove_file(&self.metadata_path));
  }
}

pub(crate) enum InstanceAcquisition {
  Primary { guard: Option<InstanceLockGuard>, listener: TcpListener, auth: Box<ServerAuth> },
  ReuseExisting { launch_url: String },
}

impl fmt::Debug for InstanceAcquisition {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Primary { guard, listener, auth } => f
        .debug_struct("Primary")
        .field("guard", guard)
        .field("listener", listener)
        .field("auth", auth)
        .finish(),
      Self::ReuseExisting { .. } => {
        f.debug_struct("ReuseExisting").field("launch_url", &"<redacted>").finish()
      }
    }
  }
}

pub(crate) async fn acquire_instance(options: ServerCliOptions) -> io::Result<InstanceAcquisition> {
  if !options.uses_single_instance() {
    let listener = bind_loopback_listener(options.port).await?;
    let port = listener.local_addr()?.port();
    return Ok(InstanceAcquisition::Primary {
      guard: None,
      listener,
      auth: Box::new(ServerAuth::new(port)),
    });
  }

  let dir = default_instance_dir();
  acquire_instance_in_dir(&dir, DEFAULT_PORT).await
}

async fn bind_loopback_listener(explicit_port: Option<u16>) -> io::Result<TcpListener> {
  match explicit_port {
    Some(port) => TcpListener::bind(loopback_address(port)).await,
    None => bind_preferred_or_ephemeral(DEFAULT_PORT).await,
  }
}

async fn acquire_instance_in_dir(
  dir: &Path,
  preferred_port: u16,
) -> io::Result<InstanceAcquisition> {
  let lock_file = match open_lock_file(dir) {
    Ok(file) => file,
    Err(error) => {
      eprintln!("Warning: could not open single-instance lock file in {}: {error}", dir.display());
      return bind_unlocked_primary(preferred_port).await;
    }
  };
  let metadata_path = dir.join(METADATA_FILE_NAME);

  for attempt in 0..HANDOFF_RETRY_ATTEMPTS {
    match lock_file.try_lock() {
      Ok(()) => return start_locked_primary(lock_file, metadata_path, preferred_port).await,
      Err(TryLockError::WouldBlock) => {
        if let Some(launch_url) = try_handoff_existing(&metadata_path).await {
          return Ok(InstanceAcquisition::ReuseExisting { launch_url });
        }
        if attempt + 1 < HANDOFF_RETRY_ATTEMPTS {
          tokio::time::sleep(HANDOFF_RETRY_DELAY).await;
        }
      }
      Err(TryLockError::Error(error)) => {
        eprintln!("Warning: file locking unavailable in {}: {error}", dir.display());
        return bind_unlocked_primary(preferred_port).await;
      }
    }
  }

  eprintln!(
    "Warning: existing instance lock did not respond to health check; starting a new instance."
  );
  bind_unlocked_primary(preferred_port).await
}

async fn start_locked_primary(
  lock_file: File,
  metadata_path: PathBuf,
  preferred_port: u16,
) -> io::Result<InstanceAcquisition> {
  let listener = bind_preferred_or_ephemeral(preferred_port).await?;
  let port = listener.local_addr()?.port();
  let auth = ServerAuth::new(port);
  let metadata = InstanceMetadata { port, health_token: auth.health_token().to_owned() };
  if let Err(error) = write_metadata_atomic(&metadata_path, &metadata) {
    eprintln!("Warning: failed to write instance metadata {}: {error}", metadata_path.display());
  }
  let guard = InstanceLockGuard { _lock_file: lock_file, metadata_path };
  Ok(InstanceAcquisition::Primary { guard: Some(guard), listener, auth: Box::new(auth) })
}

async fn bind_unlocked_primary(preferred_port: u16) -> io::Result<InstanceAcquisition> {
  let listener = bind_preferred_or_ephemeral(preferred_port).await?;
  let port = listener.local_addr()?.port();
  Ok(InstanceAcquisition::Primary { guard: None, listener, auth: Box::new(ServerAuth::new(port)) })
}

async fn bind_preferred_or_ephemeral(preferred_port: u16) -> io::Result<TcpListener> {
  match TcpListener::bind(loopback_address(preferred_port)).await {
    Ok(listener) => Ok(listener),
    Err(error)
      if matches!(error.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied) =>
    {
      TcpListener::bind(loopback_address(0)).await
    }
    Err(error) => Err(error),
  }
}

fn open_lock_file(dir: &Path) -> io::Result<File> {
  ensure_private_dir(dir)?;
  let mut options = OpenOptions::new();
  options.read(true).write(true).create(true);
  #[cfg(unix)]
  {
    options.mode(0o600);
  }
  options.open(dir.join(LOCK_FILE_NAME))
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
  let mut builder = DirBuilder::new();
  builder.recursive(true);
  #[cfg(unix)]
  {
    builder.mode(0o700);
  }
  builder.create(dir)
}

fn write_metadata_atomic(metadata_path: &Path, metadata: &InstanceMetadata) -> io::Result<()> {
  let payload = serde_json::to_vec(metadata).expect("failed to serialize instance metadata");
  let temp_name = format!("{METADATA_FILE_NAME}.{}.tmp", std::process::id());
  let temp_path = metadata_path.with_file_name(temp_name);

  let mut options = OpenOptions::new();
  options.write(true).create(true).truncate(true);
  #[cfg(unix)]
  {
    options.mode(0o600);
  }
  let mut file = options.open(&temp_path)?;
  if let Err(error) = file.write_all(&payload).and_then(|()| file.sync_all()) {
    drop(file);
    drop(fs::remove_file(&temp_path));
    return Err(error);
  }
  drop(file);

  for attempt in 0..METADATA_IO_RETRIES {
    match fs::rename(&temp_path, metadata_path) {
      Ok(()) => return Ok(()),
      Err(error)
        if attempt + 1 < METADATA_IO_RETRIES && error.kind() == io::ErrorKind::PermissionDenied =>
      {
        std::thread::sleep(METADATA_IO_RETRY_DELAY);
      }
      Err(error) => {
        drop(fs::remove_file(&temp_path));
        return Err(error);
      }
    }
  }
  unreachable!("metadata rename retry loop always returns on final attempt")
}

async fn try_handoff_existing(metadata_path: &Path) -> Option<String> {
  let metadata = read_metadata(metadata_path)?;
  probe_existing_instance(metadata.port, &metadata.health_token).await
}

fn read_metadata(metadata_path: &Path) -> Option<InstanceMetadata> {
  for attempt in 0..METADATA_IO_RETRIES {
    match fs::read(metadata_path) {
      Ok(bytes) => return serde_json::from_slice(&bytes).ok(),
      Err(error)
        if attempt + 1 < METADATA_IO_RETRIES && error.kind() == io::ErrorKind::PermissionDenied =>
      {
        std::thread::sleep(METADATA_IO_RETRY_DELAY);
      }
      Err(_) => return None,
    }
  }
  None
}

async fn probe_existing_instance(port: u16, health_token: &str) -> Option<String> {
  if port == 0 || !is_valid_token(health_token) {
    return None;
  }
  let address = loopback_address(port);
  let request = format!(
    "GET /api/health HTTP/1.1\r\n\
     Host: {address}\r\n\
     {HEALTH_TOKEN_HEADER_NAME}: {health_token}\r\n\
     Connection: close\r\n\r\n"
  );

  let raw_response = tokio::time::timeout(HEALTH_PROBE_TIMEOUT, async {
    let mut stream = TcpStream::connect(address).await.ok()?;
    stream.write_all(request.as_bytes()).await.ok()?;
    let mut response = Vec::with_capacity(512);
    let read_limit =
      u64::try_from(MAX_HEALTH_RESPONSE_BYTES + 1).expect("health response limit fits in u64");
    let mut limited = stream.take(read_limit);
    limited.read_to_end(&mut response).await.ok()?;
    Some(response)
  })
  .await
  .ok()??;

  parse_health_response(&raw_response, port)
}

fn parse_health_response(raw_response: &[u8], expected_port: u16) -> Option<String> {
  if raw_response.len() > MAX_HEALTH_RESPONSE_BYTES {
    return None;
  }
  let split_offset = raw_response.windows(4).position(|window| window == b"\r\n\r\n")?;
  let head = std::str::from_utf8(&raw_response[..split_offset]).ok()?;
  let status_line = head.lines().next()?;
  let mut status_parts = status_line.split_whitespace();
  if status_parts.next()? != "HTTP/1.1" || status_parts.next()? != "200" {
    return None;
  }

  let body = &raw_response[split_offset + 4..];
  let parsed: HealthResponse = serde_json::from_slice(body).ok()?;
  let expected_prefix = format!("http://127.0.0.1:{expected_port}/launch?token=");
  let token = parsed.launch_url.strip_prefix(&expected_prefix)?;
  if !is_valid_token(token) {
    return None;
  }
  Some(parsed.launch_url)
}

const fn loopback_address(port: u16) -> SocketAddr {
  SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
}

fn default_instance_dir() -> PathBuf {
  #[cfg(target_os = "windows")]
  {
    if let Some(local_app_data) = non_empty_env_path("LOCALAPPDATA") {
      return local_app_data.join(APP_DIR_NAME);
    }
    if let Some(user_profile) = non_empty_env_path("USERPROFILE") {
      return user_profile.join("AppData").join("Local").join(APP_DIR_NAME);
    }
  }

  #[cfg(target_os = "macos")]
  {
    if let Some(home) = non_empty_env_path("HOME") {
      return home.join("Library").join("Application Support").join(APP_DIR_NAME);
    }
  }

  #[cfg(all(unix, not(target_os = "macos")))]
  {
    if let Some(runtime_dir) = non_empty_env_path("XDG_RUNTIME_DIR") {
      return runtime_dir.join(APP_DIR_NAME);
    }
    if let Some(data_home) = non_empty_env_path("XDG_DATA_HOME") {
      return data_home.join(APP_DIR_NAME);
    }
    if let Some(home) = non_empty_env_path("HOME") {
      return home.join(".local").join("share").join(APP_DIR_NAME);
    }
  }

  std::env::temp_dir().join(APP_DIR_NAME)
}

fn non_empty_env_path(name: &str) -> Option<PathBuf> {
  std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
#[path = "instance_test.rs"]
mod tests;
