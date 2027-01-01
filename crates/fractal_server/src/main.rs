//! A concurrent fractal explorer backend server.
//!
//! This application renders fractals using a custom thread pool and streams dirty `64x64` tiles to
//! a web client via `WebSockets` paced by client `rAF` frame acknowledgments.

#![forbid(unsafe_code)]

mod render;
mod server;
mod thread_worker;

use std::num::NonZeroU32;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Router, middleware};
use fractal_engine::render::FrameCursor;
use fractal_state::frame_codec::{decode_frame_ack, encode_frame, next_frame_seq};
use fractal_state::wire::{
  MAX_IMAGE_PIXELS,
  ServerMessage,
  WEBSOCKET_CLOSE_SUPERSEDED,
  encode_server_message,
  parse_client_command,
};
use futures::sink::SinkExt;
use futures::stream::{SplitSink, SplitStream, StreamExt};
use tokio::sync::watch;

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
const MAX_WEBSOCKET_FRAME_SIZE: usize = 256 * 1024;
const MAX_WEBSOCKET_MESSAGE_SIZE: usize = 256 * 1024;
const WEBSOCKET_WRITE_BUFFER_SIZE: usize = 128 * 1024;
const WEBSOCKET_CLOSE_SUPERSEDED_REASON: &str = "Superseded by another tab";
const WEBSOCKET_CLOSE_HANDSHAKE_TIMEOUT: Duration = Duration::from_millis(200);
const MAX_IN_FLIGHT_FRAMES: usize = 2;
const MAX_WEBSOCKET_WRITE_BUFFER_SIZE: usize = 136 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StreamExit {
  Superseded,
  Closed,
}

const _: () =
  assert!((MAX_WEBSOCKET_WRITE_BUFFER_SIZE as u64) >= MAX_IMAGE_PIXELS * 4 + 4 * 1024 * 1024);

/// Cumulative `rAF`-locked acknowledgment gate backed by `tokio::sync::watch`.
///
/// Steady-state refinement stays strictly `1`-in-flight; a newer `render_id` receives at most `1`
/// bounded preemption slot (`MAX_IN_FLIGHT_FRAMES == 2`) so fresh `pass 0` frames never stall
/// behind an obsolete multi-megabyte refinement frame.
struct FrameAckGate {
  sent_seq: AtomicU32,
  ack_tx: watch::Sender<u32>,
}

impl FrameAckGate {
  fn new() -> (Self, watch::Receiver<u32>) {
    let (ack_tx, ack_rx) = watch::channel(0_u32);
    (Self { sent_seq: AtomicU32::new(0), ack_tx }, ack_rx)
  }

  fn record_sent(&self, frame_seq: u32) {
    self.sent_seq.store(frame_seq, Ordering::Release);
  }

  fn record_ack(&self, ack_seq: u32) {
    let sent = self.sent_seq.load(Ordering::Acquire);
    self.ack_tx.send_if_modified(|acked| {
      if is_valid_cumulative_ack(ack_seq, *acked, sent) {
        *acked = ack_seq;
        true
      } else {
        false
      }
    });
  }
}

struct InFlightFrames {
  entries: [(u32, u32); MAX_IN_FLIGHT_FRAMES],
  len: usize,
}

impl InFlightFrames {
  const fn new() -> Self {
    Self { entries: [(0, 0); MAX_IN_FLIGHT_FRAMES], len: 0 }
  }

  const fn len(&self) -> usize {
    self.len
  }

  const fn last_render_id(&self) -> Option<u32> {
    if self.len == 0 { None } else { Some(self.entries[self.len - 1].1) }
  }

  fn push(&mut self, frame_seq: u32, render_id: u32) {
    assert!(self.len < MAX_IN_FLIGHT_FRAMES, "in-flight frame count exceeds bounded cap");
    self.entries[self.len] = (frame_seq, render_id);
    self.len += 1;
  }

  fn reap(&mut self, acked_seq: u32) {
    if acked_seq == 0 {
      return;
    }
    let mut keep_start = 0;
    while keep_start < self.len {
      let sent = self.entries[keep_start].0;
      if sent == acked_seq || is_seq_after(acked_seq, sent) {
        keep_start += 1;
      } else {
        break;
      }
    }
    self.entries.copy_within(keep_start..self.len, 0);
    self.len -= keep_start;
  }
}

const fn is_valid_cumulative_ack(ack_seq: u32, acked: u32, sent: u32) -> bool {
  is_seq_after(ack_seq, acked) && (ack_seq == sent || is_seq_after(sent, ack_seq))
}

const fn is_seq_after(candidate: u32, baseline: u32) -> bool {
  if candidate == 0 || candidate == baseline {
    return false;
  }
  if baseline == 0 {
    return true;
  }
  candidate.wrapping_sub(baseline) < (u32::MAX / 2)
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
    Err(error) => {
      eprintln!("Error: {error}");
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
    Err(error) => {
      eprintln!("Error: failed to bind TCP listener: {error}");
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

  if let Err(error) = serve_result {
    eprintln!("Error: server exited unexpectedly: {error}");
    return ExitCode::FAILURE;
  }
  ExitCode::SUCCESS
}

fn build_router(app_state: Arc<AppState>) -> Router {
  Router::new()
    .route("/api/health", get(health_handler))
    .route("/launch", get(launch_handler))
    .route("/ws/stream_fractal", get(websocket_handler))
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

async fn websocket_handler(
  headers: HeaderMap,
  State(app_state): State<Arc<AppState>>,
  websocket_upgrade: WebSocketUpgrade,
) -> Response {
  if !app_state.auth().is_authorized_websocket(&headers) {
    return StatusCode::FORBIDDEN.into_response();
  }
  if !app_state.try_touch_activity() {
    return service_unavailable_response();
  }
  println!("Connecting to /ws/stream_fractal ...");

  websocket_upgrade
    .max_frame_size(MAX_WEBSOCKET_FRAME_SIZE)
    .max_message_size(MAX_WEBSOCKET_MESSAGE_SIZE)
    .write_buffer_size(WEBSOCKET_WRITE_BUFFER_SIZE)
    .max_write_buffer_size(MAX_WEBSOCKET_WRITE_BUFFER_SIZE)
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
  let (mut sender, mut receiver) = socket.split();
  let (ack_gate, ack_rx) = FrameAckGate::new();

  let init_message = ServerMessage::from(config);
  let init_json = encode_server_message(&init_message);
  if let Err(e) = sender.send(Message::Text(init_json.into())).await {
    eprintln!("Error sending init message: {e}");
  } else {
    let exit = tokio::select! {
      () = app_state.wait_until_stale(client_id) => StreamExit::Superseded,
      exit = handle_incoming_messages(&mut receiver, app_state, client_id, &ack_gate) => exit,
      exit = send_frames(&mut sender, app_state, client_id, &ack_gate, ack_rx) => exit,
    };
    if exit == StreamExit::Superseded
      && sender
        .send(Message::Close(Some(CloseFrame {
          code: WEBSOCKET_CLOSE_SUPERSEDED,
          reason: WEBSOCKET_CLOSE_SUPERSEDED_REASON.into(),
        })))
        .await
        .is_ok()
    {
      // Drain unread in-flight frames until the peer echoes Close or EOF so closing the TCP socket
      // sends a clean FIN rather than a kernel RST that wipes CloseFrame(4000) on the client.
      drop(
        tokio::time::timeout(WEBSOCKET_CLOSE_HANDSHAKE_TIMEOUT, async {
          while let Some(Ok(message)) = receiver.next().await {
            if matches!(message, Message::Close(_)) {
              break;
            }
          }
        })
        .await,
      );
    }
  }
  drop(guard);
}

async fn handle_incoming_messages(
  receiver: &mut SplitStream<WebSocket>,
  app_state: &AppState,
  client_id: u64,
  ack_gate: &FrameAckGate,
) -> StreamExit {
  while let Some(message) = receiver.next().await {
    match message {
      Ok(Message::Text(text)) => match parse_client_command(&text) {
        Ok(command) => {
          if !app_state.handle_command_if_active(client_id, command) {
            return StreamExit::Superseded;
          }
        }
        Err(e) => eprintln!("Error parsing message: {e}"),
      },
      Ok(Message::Binary(bytes)) => match decode_frame_ack(&bytes) {
        Ok(ack_seq) => {
          ack_gate.record_ack(ack_seq);
        }
        Err(e) => eprintln!("Error decoding frame ack: {e}"),
      },
      Ok(Message::Close(_)) => return StreamExit::Closed,
      Ok(Message::Ping(_) | Message::Pong(_)) => {}
      Err(e) => {
        eprintln!("Error receiving message: {e}");
        return StreamExit::Closed;
      }
    }
  }
  StreamExit::Closed
}

async fn send_frames(
  sender: &mut SplitSink<WebSocket, Message>,
  app_state: &AppState,
  client_id: u64,
  ack_gate: &FrameAckGate,
  mut ack_rx: watch::Receiver<u32>,
) -> StreamExit {
  let mut sent_frame_seq = 0_u32;
  let mut cursor = FrameCursor::new();
  let mut in_flight = InFlightFrames::new();

  loop {
    in_flight.reap(*ack_rx.borrow_and_update());
    if in_flight.len() >= MAX_IN_FLIGHT_FRAMES {
      if ack_rx.changed().await.is_err() {
        return StreamExit::Closed;
      }
      continue;
    }

    let frame_notified = app_state.frame_notify().notified();
    tokio::pin!(frame_notified);
    frame_notified.as_mut().enable();

    let skip_render_id = in_flight.last_render_id();
    match app_state.poll_frame_if_active(client_id, &mut cursor, skip_render_id) {
      FramePoll::Ready { frame } => {
        let render_id = frame.render_id;
        sent_frame_seq = next_frame_seq(sent_frame_seq);
        ack_gate.record_sent(sent_frame_seq);
        in_flight.push(sent_frame_seq, render_id);
        let payload = encode_frame(sent_frame_seq, &frame);
        // Release the FrameUpdate's Arc<SafeImage> before awaiting socket flush so slower TCP
        // drains do not trigger copy-on-contention buffer allocations on subsequent pan/zooms.
        drop(frame);
        if let Err(e) = sender.send(Message::Binary(payload.into())).await {
          eprintln!("Error sending message: {e}");
          return StreamExit::Closed;
        }
      }
      FramePoll::Pending => {
        if in_flight.len() == 0 {
          frame_notified.await;
        } else {
          tokio::select! {
            () = frame_notified => {}
            changed = ack_rx.changed() => {
              if changed.is_err() {
                return StreamExit::Closed;
              }
            }
          }
        }
      }
      FramePoll::Stale => return StreamExit::Superseded,
    }
  }
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
