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
    fs::create_dir_all(&path).unwrap();
    Self { path }
  }
}

impl Drop for TempDirGuard {
  fn drop(&mut self) {
    drop(fs::remove_dir_all(&self.path));
  }
}

#[tokio::test]
async fn bind_preferred_falls_back_to_ephemeral_when_port_is_busy() {
  let blocker = TcpListener::bind(loopback_addr(0)).await.unwrap();
  let busy_port = blocker.local_addr().unwrap().port();

  let fallback = bind_preferred_or_ephemeral(busy_port).await.unwrap();
  let fallback_port = fallback.local_addr().unwrap().port();
  assert_ne!(fallback_port, busy_port);
  assert_ne!(fallback_port, 0);

  // Explicit --port must not silently fall back when occupied.
  assert!(bind_loopback_listener(Some(busy_port)).await.is_err());
}

#[tokio::test]
async fn single_instance_lock_handoff_mints_fresh_launch_url_and_cleans_up() {
  let temp_dir = TempDirGuard::new("handoff");
  let first = acquire_instance_in_dir(&temp_dir.path, 0).await.unwrap();
  let InstanceAcquisition::Primary { guard, listener, auth } = first else {
    panic!("expected first instance to become primary");
  };
  let port = listener.local_addr().unwrap().port();
  let auth = Arc::new(*auth);

  let router = Router::new()
    .route(
      "/api/health",
      get(|headers: HeaderMap, State(state): State<Arc<ServerAuth>>| async move {
        if !state.is_authorized_health(&headers) {
          return StatusCode::FORBIDDEN.into_response();
        }
        let body =
          serde_json::to_string(&HealthResponse { launch_url: state.mint_launch_url() }).unwrap();
        (StatusCode::OK, body).into_response()
      }),
    )
    .with_state(Arc::clone(&auth));
  let server_task = tokio::spawn(async move {
    drop(axum::serve(listener, router).await);
  });

  // Second instance targeting the same lock dir must hand off via authenticated /api/health.
  let second = acquire_instance_in_dir(&temp_dir.path, 0).await.unwrap();
  let InstanceAcquisition::ReuseExisting { launch_url } = second else {
    panic!("expected second instance to reuse primary");
  };
  assert!(launch_url.starts_with(&format!("http://127.0.0.1:{port}/launch?token=")));

  // Dropping the guard removes metadata and releases the OS lock so a new primary can take over.
  server_task.abort();
  drop(guard);
  assert!(!temp_dir.path.join(METADATA_FILE_NAME).exists());

  let third = acquire_instance_in_dir(&temp_dir.path, 0).await.unwrap();
  assert!(matches!(third, InstanceAcquisition::Primary { guard: Some(_), .. }));
}

#[tokio::test]
async fn stale_metadata_without_lock_is_overwritten_by_new_primary() {
  let temp_dir = TempDirGuard::new("stale");
  let stale_metadata = InstanceMetadata { port: 65_530, health_token: "deadbeef".to_owned() };
  write_metadata_atomic(&temp_dir.path.join(METADATA_FILE_NAME), &stale_metadata).unwrap();

  let acquired = acquire_instance_in_dir(&temp_dir.path, 0).await.unwrap();
  let InstanceAcquisition::Primary { guard, listener, auth } = acquired else {
    panic!("expected stale unlocked metadata to be replaced by primary");
  };
  let fresh_port = listener.local_addr().unwrap().port();
  let saved = read_metadata(&temp_dir.path.join(METADATA_FILE_NAME)).unwrap();
  assert_eq!(saved.port, fresh_port);
  assert_eq!(saved.health_token, auth.health_token());
  drop(guard);
}

#[test]
fn parse_health_response_validates_status_prefix_and_token_format() {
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
fn health_response_and_instance_metadata_debug_redact_secrets() {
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
