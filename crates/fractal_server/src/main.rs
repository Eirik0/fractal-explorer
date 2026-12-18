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
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Router, middleware};
use fractal_state::frame_codec::encode_frame_into;
use fractal_state::wire::{MAX_IMAGE_PIXELS, ServerMessage, parse_client_command};
use futures::sink::SinkExt;
use futures::stream::{SplitSink, SplitStream, StreamExt};

use self::server::{
  AppState,
  CliAction,
  FramePoll,
  HELP_TEXT,
  HealthResponse,
  IDLE_POLL_INTERVAL,
  InstanceAcquisition,
  ServerAuth,
  ServerCliOptions,
  VERSION,
  acquire_instance,
  apply_security_headers,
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
  let launch_url = app_state.auth().mint_launch_url();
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

fn build_router(app_state: Arc<AppState>) -> Router {
  Router::new()
    .route("/api/health", get(health_handler))
    .route("/launch", get(launch_handler))
    .route("/ws/stream_fractal", get(ws_handler))
    .fallback(authenticated_static_handler)
    .layer(middleware::map_response(apply_security_headers))
    .with_state(app_state)
}

async fn wait_for_idle_shutdown(app_state: Arc<AppState>) {
  let mut interval = tokio::time::interval(IDLE_POLL_INTERVAL);
  interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
  loop {
    interval.tick().await;
    if app_state.poll_idle_shutdown() {
      println!("No active browser clients; shutting down.");
      return;
    }
  }
}

async fn health_handler(headers: HeaderMap, State(app_state): State<Arc<AppState>>) -> Response {
  if !app_state.auth().is_authorized_health(&headers) {
    return ServerAuth::forbidden_health_response();
  }
  if !app_state.try_touch_activity() {
    return service_unavailable_response();
  }
  let body =
    serde_json::to_string(&HealthResponse { launch_url: app_state.auth().mint_launch_url() })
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
  let response = app_state.auth().handle_launch(&headers, &uri);
  if response.status() == StatusCode::SEE_OTHER {
    app_state.try_touch_activity();
  }
  response
}

async fn authenticated_static_handler(
  headers: HeaderMap,
  uri: Uri,
  State(app_state): State<Arc<AppState>>,
) -> Response {
  if !app_state.auth().is_authorized_http(&headers) {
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
  if !app_state.auth().is_authorized_ws(&headers) {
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

fn service_unavailable_response() -> Response {
  (StatusCode::SERVICE_UNAVAILABLE, [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))])
    .into_response()
}

async fn stream_fractal(socket: WebSocket, app_state: &AppState) {
  let (guard, config) = app_state.connect_client();
  let client_id = guard.client_id();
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
  drop(guard);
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
      Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_)) => {}
      Err(e) => {
        eprintln!("Error receiving message: {e}");
        break;
      }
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
  let mut frame_data = Vec::new();

  loop {
    interval.tick().await;
    let snapshot = match app_state.snapshot_frame_if_active(client_id, &mut last_idle_render_id) {
      FramePoll::Ready { snapshot } => snapshot,
      FramePoll::Pending => continue,
      FramePoll::Stale => break,
    };

    encode_frame_into(&snapshot, &mut frame_data);
    if let Err(e) =
      sender.send(Message::Binary(axum::body::Bytes::copy_from_slice(&frame_data))).await
    {
      eprintln!("Error sending message: {e}");
      break;
    }
  }
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
