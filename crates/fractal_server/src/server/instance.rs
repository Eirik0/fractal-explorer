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
pub struct HealthResponse {
  pub launch_url: String,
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
pub struct InstanceLockGuard {
  _lock_file: File,
  metadata_path: PathBuf,
}

impl Drop for InstanceLockGuard {
  fn drop(&mut self) {
    // Delete sibling metadata while _lock_file still holds the exclusive OS lock.
    let _ = fs::remove_file(&self.metadata_path);
  }
}

pub enum InstanceAcquisition {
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

pub async fn acquire_instance(options: ServerCliOptions) -> io::Result<InstanceAcquisition> {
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
    Some(port) => TcpListener::bind(loopback_addr(port)).await,
    None => bind_preferred_or_ephemeral(DEFAULT_PORT).await,
  }
}

async fn bind_preferred_or_ephemeral(preferred_port: u16) -> io::Result<TcpListener> {
  match TcpListener::bind(loopback_addr(preferred_port)).await {
    Ok(listener) => Ok(listener),
    Err(err)
      if matches!(err.kind(), io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied) =>
    {
      TcpListener::bind(loopback_addr(0)).await
    }
    Err(err) => Err(err),
  }
}

const fn loopback_addr(port: u16) -> SocketAddr {
  SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
}

async fn acquire_instance_in_dir(
  dir: &Path,
  preferred_port: u16,
) -> io::Result<InstanceAcquisition> {
  let lock_file = match open_lock_file(dir) {
    Ok(file) => file,
    Err(err) => {
      eprintln!("Warning: could not open single-instance lock file in {}: {err}", dir.display());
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
      Err(TryLockError::Error(err)) => {
        eprintln!("Warning: file locking unavailable in {}: {err}", dir.display());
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
  if let Err(err) = write_metadata_atomic(&metadata_path, &metadata) {
    eprintln!("Warning: failed to write instance metadata {}: {err}", metadata_path.display());
  }
  let guard = InstanceLockGuard { _lock_file: lock_file, metadata_path };
  Ok(InstanceAcquisition::Primary { guard: Some(guard), listener, auth: Box::new(auth) })
}

async fn bind_unlocked_primary(preferred_port: u16) -> io::Result<InstanceAcquisition> {
  let listener = bind_preferred_or_ephemeral(preferred_port).await?;
  let port = listener.local_addr()?.port();
  Ok(InstanceAcquisition::Primary { guard: None, listener, auth: Box::new(ServerAuth::new(port)) })
}

async fn try_handoff_existing(metadata_path: &Path) -> Option<String> {
  let metadata = read_metadata(metadata_path)?;
  probe_existing_instance(metadata.port, &metadata.health_token).await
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

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
  let mut builder = DirBuilder::new();
  let _ = builder.recursive(true);
  #[cfg(unix)]
  {
    let _ = builder.mode(0o700);
  }
  builder.create(dir)
}

fn open_lock_file(dir: &Path) -> io::Result<File> {
  ensure_private_dir(dir)?;
  let mut options = OpenOptions::new();
  let _ = options.read(true).write(true).create(true);
  #[cfg(unix)]
  {
    let _ = options.mode(0o600);
  }
  options.open(dir.join(LOCK_FILE_NAME))
}

fn write_metadata_atomic(metadata_path: &Path, metadata: &InstanceMetadata) -> io::Result<()> {
  let payload = serde_json::to_vec(metadata).expect("failed to serialize instance metadata");
  let temp_name = format!("{METADATA_FILE_NAME}.{}.tmp", std::process::id());
  let temp_path = metadata_path.with_file_name(temp_name);

  let mut options = OpenOptions::new();
  let _ = options.write(true).create(true).truncate(true);
  #[cfg(unix)]
  {
    let _ = options.mode(0o600);
  }
  let mut file = options.open(&temp_path)?;
  if let Err(err) = file.write_all(&payload).and_then(|()| file.sync_all()) {
    drop(file);
    let _ = fs::remove_file(&temp_path);
    return Err(err);
  }
  drop(file);

  for attempt in 0..METADATA_IO_RETRIES {
    match fs::rename(&temp_path, metadata_path) {
      Ok(()) => return Ok(()),
      Err(err)
        if attempt + 1 < METADATA_IO_RETRIES && err.kind() == io::ErrorKind::PermissionDenied =>
      {
        std::thread::sleep(METADATA_IO_RETRY_DELAY);
      }
      Err(err) => {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
      }
    }
  }
  unreachable!("metadata rename retry loop always returns on final attempt")
}

fn read_metadata(metadata_path: &Path) -> Option<InstanceMetadata> {
  for attempt in 0..METADATA_IO_RETRIES {
    match fs::read(metadata_path) {
      Ok(bytes) => return serde_json::from_slice(&bytes).ok(),
      Err(err)
        if attempt + 1 < METADATA_IO_RETRIES && err.kind() == io::ErrorKind::PermissionDenied =>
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
  let addr = loopback_addr(port);
  let request = format!(
    "GET /api/health HTTP/1.1\r\n\
     Host: {addr}\r\n\
     {HEALTH_TOKEN_HEADER_NAME}: {health_token}\r\n\
     Connection: close\r\n\r\n"
  );

  let raw_response = tokio::time::timeout(HEALTH_PROBE_TIMEOUT, async {
    let mut stream = TcpStream::connect(addr).await.ok()?;
    stream.write_all(request.as_bytes()).await.ok()?;
    let mut response = Vec::with_capacity(512);
    let read_limit =
      u64::try_from(MAX_HEALTH_RESPONSE_BYTES + 1).expect("health response limit fits in u64");
    let mut limited = stream.take(read_limit);
    let _ = limited.read_to_end(&mut response).await.ok()?;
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
  let split_pos = raw_response.windows(4).position(|window| window == b"\r\n\r\n")?;
  let head = std::str::from_utf8(&raw_response[..split_pos]).ok()?;
  let status_line = head.lines().next()?;
  let mut status_parts = status_line.split_whitespace();
  if status_parts.next()? != "HTTP/1.1" || status_parts.next()? != "200" {
    return None;
  }

  let body = &raw_response[split_pos + 4..];
  let parsed: HealthResponse = serde_json::from_slice(body).ok()?;
  let expected_prefix = format!("http://127.0.0.1:{expected_port}/launch?token=");
  let token = parsed.launch_url.strip_prefix(&expected_prefix)?;
  if !is_valid_token(token) {
    return None;
  }
  Some(parsed.launch_url)
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;
  use std::sync::atomic::{AtomicU64, Ordering};

  use axum::Router;
  use axum::extract::State;
  use axum::http::{HeaderMap, StatusCode};
  use axum::response::IntoResponse;
  use axum::routing::get;

  use super::*;

  static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

  struct TempDirGuard {
    path: PathBuf,
  }

  impl TempDirGuard {
    fn new(label: &str) -> Self {
      let id = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
      let path = std::env::temp_dir()
        .join(format!("fractal-explorer-test-{label}-{}-{id}", std::process::id()));
      fs::create_dir_all(&path).expect("create test temp dir");
      Self { path }
    }
  }

  impl Drop for TempDirGuard {
    fn drop(&mut self) {
      let _ = fs::remove_dir_all(&self.path);
    }
  }

  #[tokio::test]
  async fn test_bind_preferred_falls_back_to_ephemeral_when_port_is_busy() {
    let blocker = TcpListener::bind(loopback_addr(0)).await.expect("bind blocker listener");
    let busy_port = blocker.local_addr().expect("read blocker addr").port();

    let fallback = bind_preferred_or_ephemeral(busy_port).await.expect("fallback bind");
    let fallback_port = fallback.local_addr().expect("read fallback addr").port();
    assert_ne!(fallback_port, busy_port);
    assert_ne!(fallback_port, 0);

    // Explicit --port must not silently fall back when occupied.
    assert!(bind_loopback_listener(Some(busy_port)).await.is_err());
  }

  #[tokio::test]
  async fn test_single_instance_lock_handoff_mints_fresh_launch_url_and_cleans_up() {
    let temp_dir = TempDirGuard::new("handoff");
    let first = acquire_instance_in_dir(&temp_dir.path, 0).await.expect("first acquisition");
    let InstanceAcquisition::Primary { guard, listener, auth } = first else {
      panic!("expected first instance to become primary");
    };
    let port = listener.local_addr().expect("read local addr").port();
    let auth = Arc::new(*auth);

    let router = Router::new()
      .route(
        "/api/health",
        get(|headers: HeaderMap, State(state): State<Arc<ServerAuth>>| async move {
          if !state.is_authorized_health(&headers) {
            return StatusCode::FORBIDDEN.into_response();
          }
          let body = serde_json::to_string(&HealthResponse { launch_url: state.mint_launch_url() })
            .expect("serialize health");
          (StatusCode::OK, body).into_response()
        }),
      )
      .with_state(Arc::clone(&auth));
    let server_task = tokio::spawn(async move {
      let _ = axum::serve(listener, router).await;
    });

    // Second instance targeting the same lock dir must hand off via authenticated /api/health.
    let second = acquire_instance_in_dir(&temp_dir.path, 0).await.expect("second acquisition");
    let InstanceAcquisition::ReuseExisting { launch_url } = second else {
      panic!("expected second instance to reuse primary");
    };
    assert!(launch_url.starts_with(&format!("http://127.0.0.1:{port}/launch?token=")));

    // Dropping the guard removes metadata and releases the OS lock so a new primary can take over.
    server_task.abort();
    drop(guard);
    assert!(!temp_dir.path.join(METADATA_FILE_NAME).exists());

    let third = acquire_instance_in_dir(&temp_dir.path, 0).await.expect("third acquisition");
    assert!(matches!(third, InstanceAcquisition::Primary { guard: Some(_), .. }));
  }

  #[tokio::test]
  async fn test_stale_metadata_without_lock_is_overwritten_by_new_primary() {
    let temp_dir = TempDirGuard::new("stale");
    let stale_metadata = InstanceMetadata { port: 65_530, health_token: "deadbeef".to_owned() };
    write_metadata_atomic(&temp_dir.path.join(METADATA_FILE_NAME), &stale_metadata)
      .expect("write stale metadata");

    let acquired =
      acquire_instance_in_dir(&temp_dir.path, 0).await.expect("acquire over stale metadata");
    let InstanceAcquisition::Primary { guard, listener, auth } = acquired else {
      panic!("expected stale unlocked metadata to be replaced by primary");
    };
    let fresh_port = listener.local_addr().expect("read local addr").port();
    let saved =
      read_metadata(&temp_dir.path.join(METADATA_FILE_NAME)).expect("read fresh metadata");
    assert_eq!(saved.port, fresh_port);
    assert_eq!(saved.health_token, auth.health_token());
    drop(guard);
  }

  #[test]
  fn test_parse_health_response_validates_status_prefix_and_token_format() {
    let token = "a".repeat(64);
    let valid_url = format!("http://127.0.0.1:4242/launch?token={token}");
    let ok = format!(
      "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{{\"launchUrl\":\"{valid_url}\"}}"
    );
    assert_eq!(parse_health_response(ok.as_bytes(), 4242), Some(valid_url));

    // Wrong port, wrong status, non-hex token, or evil URL must be rejected.
    assert!(parse_health_response(ok.as_bytes(), 3000).is_none());
    let forbidden =
      "HTTP/1.1 403 Forbidden\r\n\r\n{\"launchUrl\":\"http://127.0.0.1:4242/launch?token=aaa\"}";
    assert!(parse_health_response(forbidden.as_bytes(), 4242).is_none());
    let evil = format!(
      "HTTP/1.1 200 OK\r\n\r\n{{\"launchUrl\":\"https://evil.example/launch?token={token}\"}}"
    );
    assert!(parse_health_response(evil.as_bytes(), 4242).is_none());
    let short_token =
      "HTTP/1.1 200 OK\r\n\r\n{\"launchUrl\":\"http://127.0.0.1:4242/launch?token=deadbeef\"}";
    assert!(parse_health_response(short_token.as_bytes(), 4242).is_none());
  }

  #[test]
  fn test_health_response_and_instance_metadata_debug_redact_secrets() {
    let response = HealthResponse {
      launch_url: "http://127.0.0.1:3000/launch?token=secret-launch-token".to_owned(),
    };
    let metadata = InstanceMetadata { port: 3000, health_token: "secret-health-token".to_owned() };
    let reuse = InstanceAcquisition::ReuseExisting {
      launch_url: "http://127.0.0.1:3000/launch?token=secret-reuse-token".to_owned(),
    };

    let response_debug = format!("{response:?}");
    let metadata_debug = format!("{metadata:?}");
    let reuse_debug = format!("{reuse:?}");
    assert!(response_debug.contains("<redacted>"));
    assert!(!response_debug.contains("secret-launch-token"));
    assert!(metadata_debug.contains("3000"));
    assert!(metadata_debug.contains("<redacted>"));
    assert!(!metadata_debug.contains("secret-health-token"));
    assert!(reuse_debug.contains("<redacted>"));
    assert!(!reuse_debug.contains("secret-reuse-token"));
  }
}
