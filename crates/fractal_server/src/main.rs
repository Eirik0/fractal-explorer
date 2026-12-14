//! A concurrent fractal explorer backend server.
//!
//! This application renders fractals using a custom thread pool and streams the frames to a web
//! client via `WebSockets`. It supports interactive panning and zooming.

#![forbid(unsafe_code)]

mod render;
mod server;
mod thread_worker;

use std::num::NonZeroU32;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Router, middleware};
use fractal_core::Size;
use fractal_engine::render::{FrameSnapshot, RenderConfig};
use fractal_state::wire::{ClientCommand, MAX_IMAGE_PIXELS, ServerMessage, parse_client_command};
use futures::sink::SinkExt;
use futures::stream::{SplitSink, SplitStream, StreamExt};

use self::render::RenderHandle;
use self::server::{
  CliAction,
  HELP_TEXT,
  HealthResponse,
  IDLE_POLL_INTERVAL,
  IdleTracker,
  InstanceAcquisition,
  ServerAuth,
  ServerCliOptions,
  VERSION,
  acquire_instance,
  apply_security_headers,
  encode_frame,
  open_browser,
  parse_args,
  static_handler,
};

const DEFAULT_MAX_THREADS: u32 = 8;
const MAX_THREADS_CAP: u32 = 128;
const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const MAX_WS_FRAME_SIZE: usize = 256 * 1024;
const MAX_WS_MESSAGE_SIZE: usize = 256 * 1024;
const WS_WRITE_BUFFER_SIZE: usize = 128 * 1024;
const MAX_WS_WRITE_BUFFER_SIZE: usize = 136 * 1024 * 1024;

const _: () = assert!((MAX_WS_WRITE_BUFFER_SIZE as u64) >= MAX_IMAGE_PIXELS * 4 + 4 * 1024 * 1024);

#[derive(Debug)]
enum FramePoll {
  Pending,
  Ready { snapshot: FrameSnapshot },
  Stale,
}

#[derive(Debug)]
struct ActiveSession {
  active_client_id: u64,
  expected_size: Option<Size<u32>>,
  renderer: RenderHandle,
}

#[derive(Debug)]
struct AppState {
  session: Mutex<ActiveSession>,
  auth: ServerAuth,
  idle: Option<Mutex<IdleTracker>>,
}

impl AppState {
  fn new(max_threads: NonZeroU32, auth: ServerAuth, idle_exit_enabled: bool) -> Self {
    Self {
      session: Mutex::new(ActiveSession {
        active_client_id: 0,
        expected_size: None,
        renderer: RenderHandle::new(max_threads),
      }),
      auth,
      idle: idle_exit_enabled
        .then(|| Mutex::new(IdleTracker::new(Instant::now(), SystemTime::now()))),
    }
  }

  fn connect_client(&self) -> (u64, RenderConfig) {
    if let Some(idle) = &self.idle {
      idle
        .lock()
        .expect("failed to lock idle tracker")
        .on_connect(Instant::now(), SystemTime::now());
    }
    let mut session = self.session.lock().expect("failed to lock active session");
    session.active_client_id += 1;
    session.expected_size = None;
    let client_id = session.active_client_id;
    let config = session.renderer.config();
    drop(session);
    (client_id, config)
  }

  fn handle_command_if_active(&self, client_id: u64, command: ClientCommand) -> bool {
    let mut session = self.session.lock().expect("failed to lock active session");
    if session.active_client_id != client_id {
      return false;
    }
    session.handle_client_command(command);
    true
  }

  fn snapshot_frame_if_active(
    &self,
    client_id: u64,
    last_idle_render_id: &mut Option<u32>,
  ) -> FramePoll {
    let session = self.session.lock().expect("failed to lock active session");
    if session.active_client_id != client_id {
      return FramePoll::Stale;
    }
    let Some(expected_size) = session.expected_size else {
      return FramePoll::Pending;
    };
    let snapshot = session.renderer.snapshot_frame(expected_size, last_idle_render_id);
    drop(session);
    snapshot.map_or(FramePoll::Pending, |snapshot| FramePoll::Ready { snapshot })
  }

  fn disconnect_client(&self, client_id: u64) {
    {
      let session = self.session.lock().expect("failed to lock active session");
      if session.active_client_id == client_id {
        session.renderer.pause();
      }
    }
    if let Some(idle) = &self.idle {
      idle
        .lock()
        .expect("failed to lock idle tracker")
        .on_disconnect(Instant::now(), SystemTime::now());
    }
  }

  fn try_touch_activity(&self) -> bool {
    let Some(idle) = &self.idle else {
      return true;
    };
    idle
      .lock()
      .expect("failed to lock idle tracker")
      .try_touch_activity(Instant::now(), SystemTime::now())
  }

  fn poll_idle_shutdown(&self) -> bool {
    let Some(idle) = &self.idle else {
      return false;
    };
    idle.lock().expect("failed to lock idle tracker").poll_tick(Instant::now(), SystemTime::now())
  }
}

struct ConnectionGuard<'a> {
  app_state: &'a AppState,
  client_id: u64,
}

impl Drop for ConnectionGuard<'_> {
  fn drop(&mut self) {
    self.app_state.disconnect_client(self.client_id);
  }
}

impl ActiveSession {
  fn handle_client_command(&mut self, command: ClientCommand) {
    match command {
      ClientCommand::Resize { size } => {
        self.expected_size = Some(size);
        self.renderer.set_size(size);
      }
      ClientCommand::Pan { offset } => self.renderer.pan(offset),
      ClientCommand::Zoom { center, delta } => self.renderer.zoom(center, delta),
      ClientCommand::ResetView => self.renderer.reset_view(),
      ClientCommand::FractalSettings { fractal } => self.renderer.set_fractal_settings(fractal),
      ClientCommand::RenderSettings { max_iterations, strategy, passes } => {
        self.renderer.set_render_settings(max_iterations, strategy, passes);
      }
      ClientCommand::ColorSettings { palette } => self.renderer.set_color_settings(palette),
      ClientCommand::ThreadSettings { thread_count } => {
        self.renderer.set_thread_count(thread_count);
      }
    }
  }
}

fn build_router(app_state: Arc<AppState>) -> Router {
  Router::new()
    .route("/api/health", get(health_handler))
    .route("/launch", get(launch_handler))
    .route("/ws/stream_fractal", get(ws_handler))
    .fallback(authenticated_static_handler)
    .layer(middleware::map_response(apply_security_headers))
    .with_state(app_state)
}

fn main() -> ExitCode {
  let options = match parse_args(std::env::args_os().skip(1)) {
    Ok(CliAction::PrintHelp) => {
      println!("{HELP_TEXT}");
      return ExitCode::SUCCESS;
    }
    Ok(CliAction::PrintVersion) => {
      println!("fractal_explorer {VERSION}");
      return ExitCode::SUCCESS;
    }
    Ok(CliAction::Run { options }) => options,
    Err(err) => {
      eprintln!("Error: {err}");
      return ExitCode::from(2);
    }
  };

  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .expect("failed to build Tokio runtime");
  runtime.block_on(run_server(options))
}

async fn run_server(options: ServerCliOptions) -> ExitCode {
  let acquisition = match acquire_instance(options).await {
    Ok(acquisition) => acquisition,
    Err(err) => {
      eprintln!("Error: failed to bind TCP listener: {err}");
      return ExitCode::FAILURE;
    }
  };

  let (guard, listener, auth) = match acquisition {
    InstanceAcquisition::ReuseExisting { launch_url } => {
      if !open_browser(&launch_url) {
        println!("Existing instance is running. Open {launch_url}");
      }
      return ExitCode::SUCCESS;
    }
    InstanceAcquisition::Primary { guard, listener, auth } => (guard, listener, auth),
  };

  let raw_threads = thread::available_parallelism().map_or(DEFAULT_MAX_THREADS, |n| {
    u32::try_from(n.get()).unwrap_or(MAX_THREADS_CAP).min(MAX_THREADS_CAP)
  });
  let max_threads = NonZeroU32::new(raw_threads).expect("clamped parallelism >= 1");
  let app_state = Arc::new(AppState::new(max_threads, *auth, options.uses_idle_exit()));
  let launch_url = app_state.auth.mint_launch_url();
  let app = build_router(Arc::clone(&app_state));

  println!("Listening on {launch_url}");
  if !options.no_open && !open_browser(&launch_url) {
    eprintln!("Could not open browser automatically. Open {launch_url}");
  }

  let serve_result = if options.uses_idle_exit() {
    axum::serve(listener, app).with_graceful_shutdown(wait_for_idle_shutdown(app_state)).await
  } else {
    axum::serve(listener, app).await
  };
  drop(guard);

  if let Err(err) = serve_result {
    eprintln!("Error: server exited unexpectedly: {err}");
    return ExitCode::FAILURE;
  }
  ExitCode::SUCCESS
}

async fn wait_for_idle_shutdown(app_state: Arc<AppState>) {
  let mut interval = tokio::time::interval(IDLE_POLL_INTERVAL);
  interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
  loop {
    let _ = interval.tick().await;
    if app_state.poll_idle_shutdown() {
      println!("No active browser clients; shutting down.");
      return;
    }
  }
}

fn service_unavailable_response() -> Response {
  (StatusCode::SERVICE_UNAVAILABLE, [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))])
    .into_response()
}

async fn health_handler(headers: HeaderMap, State(app_state): State<Arc<AppState>>) -> Response {
  if !app_state.auth.is_authorized_health(&headers) {
    return ServerAuth::forbidden_health_response();
  }
  if !app_state.try_touch_activity() {
    return service_unavailable_response();
  }
  let body =
    serde_json::to_string(&HealthResponse { launch_url: app_state.auth.mint_launch_url() })
      .expect("failed to serialize health response");
  (
    StatusCode::OK,
    [
      (header::CONTENT_TYPE, HeaderValue::from_static("application/json")),
      (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
    ],
    body,
  )
    .into_response()
}

async fn launch_handler(
  headers: HeaderMap,
  uri: Uri,
  State(app_state): State<Arc<AppState>>,
) -> Response {
  let response = app_state.auth.handle_launch(&headers, &uri);
  if response.status() == StatusCode::SEE_OTHER {
    let _ = app_state.try_touch_activity();
  }
  response
}

async fn authenticated_static_handler(
  headers: HeaderMap,
  uri: Uri,
  State(app_state): State<Arc<AppState>>,
) -> Response {
  if !app_state.auth.is_authorized_http(&headers) {
    return ServerAuth::unauthorized_http_response();
  }
  if !app_state.try_touch_activity() {
    return service_unavailable_response();
  }
  static_handler(uri).await.into_response()
}

async fn ws_handler(
  headers: HeaderMap,
  State(app_state): State<Arc<AppState>>,
  ws_upgrade: WebSocketUpgrade,
) -> Response {
  if !app_state.auth.is_authorized_ws(&headers) {
    return StatusCode::FORBIDDEN.into_response();
  }
  if !app_state.try_touch_activity() {
    return service_unavailable_response();
  }
  println!("Connecting to /ws/stream_fractal ...");

  ws_upgrade
    .max_frame_size(MAX_WS_FRAME_SIZE)
    .max_message_size(MAX_WS_MESSAGE_SIZE)
    .write_buffer_size(WS_WRITE_BUFFER_SIZE)
    .max_write_buffer_size(MAX_WS_WRITE_BUFFER_SIZE)
    .on_upgrade(move |socket| async move {
      stream_fractal(socket, &app_state).await;
      println!("Disconnecting from /ws/stream_fractal");
    })
}

async fn stream_fractal(socket: WebSocket, app_state: &AppState) {
  let (client_id, config) = app_state.connect_client();
  let _guard = ConnectionGuard { app_state, client_id };
  let (mut sender, receiver) = socket.split();

  let init_message = ServerMessage::from(config);
  let init_json =
    serde_json::to_string(&init_message).expect("failed to serialize server init message");
  if let Err(e) = sender.send(Message::Text(init_json.into())).await {
    eprintln!("Error sending init message: {e}");
  } else {
    tokio::select! {
      () = handle_incoming_messages(receiver, app_state, client_id) => {},
      () = send_frames(sender, app_state, client_id) => {},
    }
  }
}

async fn handle_incoming_messages(
  mut receiver: SplitStream<WebSocket>,
  app_state: &AppState,
  client_id: u64,
) {
  while let Some(message) = receiver.next().await {
    match message {
      Ok(Message::Text(text)) => match parse_client_command(&text) {
        Ok(command) => {
          if !app_state.handle_command_if_active(client_id, command) {
            break;
          }
        }
        Err(e) => eprintln!("Error parsing message: {e}"),
      },
      Ok(Message::Close(_)) => break,
      Err(e) => {
        eprintln!("Error receiving message: {e}");
        break;
      }
      _ => {}
    }
  }
}

async fn send_frames(
  mut sender: SplitSink<WebSocket, Message>,
  app_state: &AppState,
  client_id: u64,
) {
  let mut interval = tokio::time::interval(FRAME_INTERVAL);
  interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
  let mut last_idle_render_id = None;

  loop {
    let _ = interval.tick().await;
    let snapshot = match app_state.snapshot_frame_if_active(client_id, &mut last_idle_render_id) {
      FramePoll::Ready { snapshot } => snapshot,
      FramePoll::Pending => continue,
      FramePoll::Stale => break,
    };

    let frame_data = encode_frame(&snapshot);
    if let Err(e) = sender.send(Message::Binary(frame_data.into())).await {
      eprintln!("Error sending message: {e}");
      break;
    }
  }
}

#[cfg(test)]
mod tests {
  use std::net::SocketAddr;
  use std::time::Instant;

  use fractal_engine::render::{PassMask, RenderStrategy};
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::{TcpListener, TcpStream};

  use super::*;

  async fn spawn_test_server_with_auth(
    max_threads: u32,
    build_auth: impl FnOnce(u16) -> ServerAuth,
  ) -> (SocketAddr, Arc<AppState>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ephemeral test listener");
    let addr = listener.local_addr().expect("read local addr");
    let threads = NonZeroU32::new(max_threads).expect("non-zero");
    let app_state = Arc::new(AppState::new(threads, build_auth(addr.port()), false));
    let router = build_router(Arc::clone(&app_state));
    let task = tokio::spawn(async move {
      let _ = axum::serve(listener, router).await;
    });
    (addr, app_state, task)
  }

  async fn spawn_test_server(
    max_threads: u32,
  ) -> (SocketAddr, Arc<AppState>, tokio::task::JoinHandle<()>) {
    spawn_test_server_with_auth(max_threads, ServerAuth::new_for_test).await
  }

  async fn send_http_request(addr: SocketAddr, request: &str) -> (TcpStream, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect to test server");
    stream.write_all(request.as_bytes()).await.expect("write http request");

    let mut headers = Vec::new();
    let mut byte = [0u8; 1];
    while !headers.ends_with(b"\r\n\r\n") {
      assert_eq!(stream.read(&mut byte).await.expect("read response header"), 1);
      headers.push(byte[0]);
    }
    let header_str = String::from_utf8(headers).expect("utf-8 response headers");
    (stream, header_str)
  }

  async fn connect_ws(addr: SocketAddr, auth: &ServerAuth) -> TcpStream {
    let cookie = auth.session_cookie_header();
    let request = format!(
      "GET /ws/stream_fractal HTTP/1.1\r\n\
       Host: {addr}\r\n\
       Origin: http://{addr}\r\n\
       Cookie: {cookie}\r\n\
       Upgrade: websocket\r\n\
       Connection: Upgrade\r\n\
       Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
       Sec-WebSocket-Version: 13\r\n\r\n"
    );
    let (stream, header_str) = send_http_request(addr, &request).await;
    assert!(header_str.starts_with("HTTP/1.1 101"), "expected 101 upgrade, got: {header_str}");
    stream
  }

  fn encode_masked_client_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mask = [0x12u8, 0x34, 0x56, 0x78];
    let mut frame = Vec::with_capacity(payload.len() + 14);
    frame.push((u8::from(fin) << 7) | (opcode & 0x0F));
    if payload.len() < 126 {
      #[expect(clippy::cast_possible_truncation, reason = "payload.len() < 126 fits in u8")]
      frame.push(0x80 | (payload.len() as u8));
    } else if let Ok(len16) = u16::try_from(payload.len()) {
      frame.push(0x80 | 0x7E);
      frame.extend_from_slice(&len16.to_be_bytes());
    } else {
      frame.push(0x80 | 0x7F);
      frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (index, &byte) in payload.iter().enumerate() {
      frame.push(byte ^ mask[index % 4]);
    }
    frame
  }

  async fn read_server_ws_frame(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut header = [0u8; 2];
    if stream.read_exact(&mut header).await.is_err() {
      return None;
    }
    let opcode = header[0] & 0x0F;
    let payload_len = match header[1] & 0x7F {
      126 => {
        let mut ext = [0u8; 2];
        let _ = stream.read_exact(&mut ext).await.ok()?;
        usize::from(u16::from_be_bytes(ext))
      }
      127 => {
        let mut ext = [0u8; 8];
        let _ = stream.read_exact(&mut ext).await.ok()?;
        usize::try_from(u64::from_be_bytes(ext)).ok()?
      }
      len => usize::from(len),
    };
    let mut payload = vec![0u8; payload_len];
    let _ = stream.read_exact(&mut payload).await.ok()?;
    Some((opcode, payload))
  }

  #[test]
  fn test_client_command_updates_client_size_and_session_handoff_preserves_new_client() {
    let app_state =
      AppState::new(NonZeroU32::new(2).expect("non-zero"), ServerAuth::new_for_test(3000), false);
    let (stale_client_id, _) = app_state.connect_client();
    assert!(
      app_state
        .handle_command_if_active(stale_client_id, ClientCommand::Resize { size: Size::new(8, 8) })
    );

    // Connecting a newer client resets expected_size to None and marks the previous client stale.
    let (active_client_id, _) = app_state.connect_client();
    let mut stale_last_idle = None;
    assert!(matches!(
      app_state.snapshot_frame_if_active(stale_client_id, &mut stale_last_idle),
      FramePoll::Stale
    ));
    assert!(matches!(
      app_state.snapshot_frame_if_active(active_client_id, &mut stale_last_idle),
      FramePoll::Pending
    ));

    assert!(
      app_state.handle_command_if_active(
        active_client_id,
        ClientCommand::Resize { size: Size::new(4, 4) }
      )
    );
    assert!(app_state.handle_command_if_active(
      active_client_id,
      ClientCommand::ThreadSettings { thread_count: NonZeroU32::MIN }
    ));
    assert!(app_state.handle_command_if_active(
      active_client_id,
      ClientCommand::RenderSettings {
        max_iterations: 64,
        strategy: RenderStrategy::FloodFillDepthFirst,
        passes: PassMask::DEFAULT,
      },
    ));
    assert_eq!(
      app_state.session.lock().expect("lock active session").expected_size,
      Some(Size::new(4, 4))
    );

    // Stale client commands, frame polls, and disconnect pauses must not affect the newer active
    // session.
    assert!(!app_state.handle_command_if_active(
      stale_client_id,
      ClientCommand::RenderSettings {
        max_iterations: 9_999,
        strategy: RenderStrategy::Scanline,
        passes: PassMask::DEFAULT
      },
    ));
    assert!(matches!(
      app_state.snapshot_frame_if_active(stale_client_id, &mut stale_last_idle),
      FramePoll::Stale
    ));
    app_state.disconnect_client(stale_client_id);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_idle = None;
    let mut completed = false;
    while Instant::now() < deadline {
      if matches!(
        app_state.snapshot_frame_if_active(active_client_id, &mut last_idle),
        FramePoll::Ready { .. }
      ) && last_idle.is_some()
      {
        completed = true;
        break;
      }
      thread::sleep(Duration::from_millis(2));
    }
    assert!(completed);
    let config = app_state.session.lock().expect("lock active session").renderer.config();
    assert_eq!(config.max_iterations, 64);
    assert_eq!(config.thread_count(), NonZeroU32::MIN);
  }

  #[tokio::test]
  async fn test_ws_ignores_out_of_range_messages_without_panicking() {
    let (addr, app_state, server_task) = spawn_test_server(2).await;
    let mut stream = connect_ws(addr, &app_state.auth).await;

    let (opcode, init_payload) =
      read_server_ws_frame(&mut stream).await.expect("initial init frame");
    assert_eq!(opcode, 1);
    assert!(init_payload.starts_with(br#"{"type":"0""#));

    for invalid_payload in [
      r#"{"type":"0","width":0,"height":100}"#,
      r#"{"type":"0","width":16384,"height":16384}"#,
      r#"{"type":"4","maxIterations":0,"strategy":"0","passMask":1}"#,
      r#"{"type":"4","maxIterations":100,"strategy":"0","passMask":0}"#,
      r#"{"type":"5","palette":[{"r":0,"g":0,"b":0,"steps":0}]}"#,
      "{malformed",
    ] {
      let frame = encode_masked_client_frame(true, 1, invalid_payload.as_bytes());
      stream.write_all(&frame).await.expect("write invalid json frame");
    }

    let valid_resize = encode_masked_client_frame(true, 1, br#"{"type":"0","width":4,"height":4}"#);
    stream.write_all(&valid_resize).await.expect("write valid resize frame");
    let (frame_opcode, _) =
      tokio::time::timeout(Duration::from_secs(3), read_server_ws_frame(&mut stream))
        .await
        .expect("frame timeout")
        .expect("frame");
    assert_eq!(frame_opcode, 2);
    assert_eq!(
      app_state.session.lock().expect("lock session").expected_size,
      Some(Size::new(4, 4))
    );

    server_task.abort();
  }

  #[tokio::test]
  async fn test_ws_rejects_oversized_frame_and_fragmented_message() {
    let (addr, app_state, server_task) = spawn_test_server(2).await;

    let mut stream_frame = connect_ws(addr, &app_state.auth).await;
    let _ = read_server_ws_frame(&mut stream_frame).await.expect("init frame");
    let oversized_frame = encode_masked_client_frame(true, 1, &vec![b'a'; MAX_WS_FRAME_SIZE + 1]);
    let _ = stream_frame.write_all(&oversized_frame).await;
    let closed_frame = tokio::time::timeout(Duration::from_secs(3), async {
      matches!(read_server_ws_frame(&mut stream_frame).await, None | Some((8, _)))
    })
    .await
    .expect("oversized frame close timeout");
    assert!(closed_frame, "expected server to close connection on oversized frame");

    // Two fragmented frames each <= MAX_WS_FRAME_SIZE whose combined payload exceeds
    // MAX_WS_MESSAGE_SIZE.
    let mut stream_msg = connect_ws(addr, &app_state.auth).await;
    let _ = read_server_ws_frame(&mut stream_msg).await.expect("init frame");
    let half = MAX_WS_MESSAGE_SIZE / 2 + 1;
    let frag1 = encode_masked_client_frame(false, 1, &vec![b'a'; half]);
    let frag2 = encode_masked_client_frame(true, 0, &vec![b'b'; half]);
    stream_msg.write_all(&frag1).await.expect("write first fragment");
    let _ = stream_msg.write_all(&frag2).await;
    let closed_msg = tokio::time::timeout(Duration::from_secs(3), async {
      matches!(read_server_ws_frame(&mut stream_msg).await, None | Some((8, _)))
    })
    .await
    .expect("oversized fragmented message close timeout");
    assert!(closed_msg, "expected server to close connection on oversized fragmented message");

    server_task.abort();
  }

  #[tokio::test]
  async fn test_http_launch_and_ws_upgrade_auth_end_to_end() {
    let (addr, app_state, server_task) = spawn_test_server_with_auth(2, |port| {
      let auth = ServerAuth::new_for_test(port);
      #[cfg(debug_assertions)]
      let auth = auth.with_dev_token("dev-proxy-secret".to_owned());
      auth
    })
    .await;

    let (_, root_unauth) =
      send_http_request(addr, &format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(root_unauth.starts_with("HTTP/1.1 403"));

    let launch_path = app_state
      .auth
      .mint_launch_url()
      .strip_prefix(&format!("http://{addr}"))
      .expect("origin prefix")
      .to_owned();
    let (_, launch_resp) =
      send_http_request(addr, &format!("GET {launch_path} HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(launch_resp.starts_with("HTTP/1.1 303"));
    assert!(launch_resp.contains("location: /"));
    let cookie = app_state.auth.session_cookie_header();
    assert!(
      launch_resp.contains(&format!("set-cookie: {cookie}; HttpOnly; SameSite=Strict; Path=/"))
    );

    let (_, replay_resp) =
      send_http_request(addr, &format!("GET {launch_path} HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(replay_resp.starts_with("HTTP/1.1 403"));

    let (_, root_auth) = send_http_request(
      addr,
      &format!("GET / HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\n\r\n"),
    )
    .await;
    #[cfg(feature = "embed-assets")]
    assert!(root_auth.starts_with("HTTP/1.1 200"));
    #[cfg(not(feature = "embed-assets"))]
    assert!(root_auth.starts_with("HTTP/1.1 404"));

    for bad_ws in [
      format!(
        "GET /ws/stream_fractal HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
      ),
      format!(
        "GET /ws/stream_fractal HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://evil.example\r\nCookie: {cookie}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
      ),
      format!(
        "GET /ws/stream_fractal HTTP/1.1\r\nHost: evil.example:{}\r\nOrigin: http://{addr}\r\nCookie: {cookie}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        addr.port()
      ),
      format!(
        "GET /ws/stream_fractal HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
      ),
    ] {
      let (_, resp) = send_http_request(addr, &bad_ws).await;
      assert!(resp.starts_with("HTTP/1.1 403"), "expected 403 for invalid WS upgrade, got: {resp}");
    }

    #[cfg(debug_assertions)]
    {
      let dev_ws = format!(
        "GET /ws/stream_fractal HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://127.0.0.1:5173\r\n\
         x-fractal-dev-token: dev-proxy-secret\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
      );
      let (_, resp) = send_http_request(addr, &dev_ws).await;
      assert!(resp.starts_with("HTTP/1.1 101"), "expected 101 for valid dev proxy WS, got: {resp}");
    }

    server_task.abort();
  }

  #[tokio::test]
  async fn test_http_responses_include_strict_security_headers() {
    let (addr, app_state, server_task) = spawn_test_server(2).await;
    let cookie = app_state.auth.session_cookie_header();
    let launch_path = app_state
      .auth
      .mint_launch_url()
      .strip_prefix(&format!("http://{addr}"))
      .expect("origin prefix")
      .to_owned();

    let assert_strict_headers = |headers: &str| {
      assert!(
        headers.contains(
          "content-security-policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'\r\n"
        ),
        "missing strict CSP header in: {headers}"
      );
      assert!(
        headers.contains("x-content-type-options: nosniff\r\n"),
        "missing nosniff header in: {headers}"
      );
      assert!(
        headers.contains("referrer-policy: no-referrer\r\n"),
        "missing referrer-policy header in: {headers}"
      );
    };

    let (_, unauth_headers) =
      send_http_request(addr, &format!("GET / HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(unauth_headers.starts_with("HTTP/1.1 403"));
    assert_strict_headers(&unauth_headers);

    let (_, launch_headers) =
      send_http_request(addr, &format!("GET {launch_path} HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(launch_headers.starts_with("HTTP/1.1 303"));
    assert_strict_headers(&launch_headers);

    let (_, root_headers) = send_http_request(
      addr,
      &format!("GET / HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\n\r\n"),
    )
    .await;
    assert_strict_headers(&root_headers);

    let (_, missing_headers) = send_http_request(
      addr,
      &format!("GET /missing.js HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\n\r\n"),
    )
    .await;
    assert!(missing_headers.starts_with("HTTP/1.1 404"));
    assert_strict_headers(&missing_headers);

    server_task.abort();
  }

  #[tokio::test]
  async fn test_health_endpoint_authenticates_and_mints_usable_launch_url() {
    let (addr, app_state, server_task) = spawn_test_server(2).await;
    let health_token = app_state.auth.health_token().to_owned();

    let (_, unauth) =
      send_http_request(addr, &format!("GET /api/health HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(unauth.starts_with("HTTP/1.1 403"));

    let (_, with_origin) = send_http_request(
      addr,
      &format!(
        "GET /api/health HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nx-fractal-health-token: {health_token}\r\n\r\n"
      ),
    )
    .await;
    assert!(with_origin.starts_with("HTTP/1.1 403"));

    let (mut stream, ok_headers) = send_http_request(
      addr,
      &format!(
        "GET /api/health HTTP/1.1\r\nHost: {addr}\r\nx-fractal-health-token: {health_token}\r\nConnection: close\r\n\r\n"
      ),
    )
    .await;
    assert!(ok_headers.starts_with("HTTP/1.1 200"));
    assert!(ok_headers.contains("cache-control: no-store\r\n"));
    let mut body = Vec::new();
    let _ = stream.read_to_end(&mut body).await.expect("read health body");
    let health: HealthResponse = serde_json::from_slice(&body).expect("parse health response");

    let launch_path =
      health.launch_url.strip_prefix(&format!("http://{addr}")).expect("origin prefix").to_owned();
    let (_, launch_resp) =
      send_http_request(addr, &format!("GET {launch_path} HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(launch_resp.starts_with("HTTP/1.1 303"));
    let (_, replay_resp) =
      send_http_request(addr, &format!("GET {launch_path} HTTP/1.1\r\nHost: {addr}\r\n\r\n")).await;
    assert!(replay_resp.starts_with("HTTP/1.1 403"));

    server_task.abort();
  }

  #[tokio::test]
  async fn test_health_endpoint_returns_service_unavailable_once_idle_shutdown_commits() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind ephemeral test listener");
    let addr = listener.local_addr().expect("read local addr");
    let app_state = Arc::new(AppState::new(
      NonZeroU32::new(2).expect("non-zero"),
      ServerAuth::new_for_test(addr.port()),
      true,
    ));
    let health_token = app_state.auth.health_token().to_owned();
    let router = build_router(Arc::clone(&app_state));
    let server_task = tokio::spawn(async move {
      let _ = axum::serve(listener, router).await;
    });

    {
      let idle_mutex = app_state.idle.as_ref().expect("idle tracker enabled");
      let mut tracker = idle_mutex.lock().expect("lock idle tracker");
      let mut mono = Instant::now();
      let mut wall = SystemTime::now();
      tracker.on_connect(mono, wall);
      tracker.on_disconnect(mono, wall);
      let mut triggered = false;
      for _ in 0..25 {
        mono += IDLE_POLL_INTERVAL;
        wall += IDLE_POLL_INTERVAL;
        if tracker.poll_tick(mono, wall) {
          triggered = true;
          break;
        }
      }
      assert!(triggered);
    }

    let (_, resp) = send_http_request(
      addr,
      &format!(
        "GET /api/health HTTP/1.1\r\nHost: {addr}\r\nx-fractal-health-token: {health_token}\r\nConnection: close\r\n\r\n"
      ),
    )
    .await;
    assert!(resp.starts_with("HTTP/1.1 503"), "expected 503 during idle shutdown, got: {resp}");
    assert!(resp.contains("cache-control: no-store\r\n"));

    let cookie = app_state.auth.session_cookie_header();
    let (_, static_resp) = send_http_request(
      addr,
      &format!("GET / HTTP/1.1\r\nHost: {addr}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"),
    )
    .await;
    assert!(
      static_resp.starts_with("HTTP/1.1 503"),
      "expected 503 on static load during idle shutdown, got: {static_resp}"
    );

    let (_, ws_resp) = send_http_request(
      addr,
      &format!(
        "GET /ws/stream_fractal HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nCookie: {cookie}\r\n\
         Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
      ),
    )
    .await;
    assert!(
      ws_resp.starts_with("HTTP/1.1 503"),
      "expected 503 on WS upgrade during idle shutdown, got: {ws_resp}"
    );

    server_task.abort();
  }
}
