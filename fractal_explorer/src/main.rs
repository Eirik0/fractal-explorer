//! A concurrent fractal explorer backend server.
//!
//! This application renders fractals using a custom thread pool and streams the frames to a web client via `WebSockets`. It
//! supports interactive panning and zooming.

mod cartesian_space;
mod fractals;
mod palette;
mod render;
mod safe_image;
mod server;
mod thread_worker;

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use futures::sink::SinkExt;
use futures::stream::{SplitSink, SplitStream, StreamExt};

use self::cartesian_space::{Point, Size};
use self::render::{FrameSnapshot, PassMask, RenderConfig, RenderHandle};
use self::server::{ClientMessage, ServerMessage, encode_frame, static_handler};

const DEFAULT_MAX_THREADS: usize = 8;
const MAX_THREADS_CAP: usize = 128;
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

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
}

impl AppState {
  fn new(max_threads: usize) -> Self {
    Self {
      session: Mutex::new(ActiveSession {
        active_client_id: 0,
        expected_size: None,
        renderer: RenderHandle::new(max_threads),
      }),
    }
  }

  fn connect_client(&self) -> (u64, RenderConfig) {
    let mut session = self.session.lock().expect("failed to lock active session");
    session.active_client_id += 1;
    session.expected_size = None;
    let client_id = session.active_client_id;
    let config = session.renderer.config();
    drop(session);
    (client_id, config)
  }

  fn handle_message_if_active(&self, client_id: u64, client_message: ClientMessage) -> bool {
    let mut session = self.session.lock().expect("failed to lock active session");
    if session.active_client_id != client_id {
      return false;
    }
    session.handle_client_message(client_message);
    true
  }

  fn snapshot_frame_if_active(&self, client_id: u64, last_idle_render_id: &mut Option<u32>) -> FramePoll {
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

  fn pause_if_active(&self, client_id: u64) {
    let session = self.session.lock().expect("failed to lock active session");
    if session.active_client_id == client_id {
      session.renderer.pause();
    }
  }
}

impl ActiveSession {
  fn handle_client_message(&mut self, client_message: ClientMessage) {
    match client_message {
      ClientMessage::Resize { width, height } => {
        assert!(width > 0 && height > 0, "client resize dimensions must be non-zero");
        let size = Size { width, height };
        self.expected_size = Some(size);
        self.renderer.set_size(size);
      }
      ClientMessage::Pan { dx, dy } => self.renderer.pan(Point { x: dx, y: dy }),
      ClientMessage::Zoom { x, y, delta } => self.renderer.zoom(Point { x, y }, delta),
      ClientMessage::ResetView => self.renderer.reset_view(),
      ClientMessage::FractalSettings { fractal } => self.renderer.set_fractal_settings(fractal.into()),
      ClientMessage::RenderSettings { max_iterations, strategy, pass_mask } => {
        self.renderer.set_render_settings(max_iterations, strategy.into(), PassMask::new(pass_mask));
      }
      ClientMessage::ColorSettings { palette } => self.renderer.set_color_settings(palette.into()),
      ClientMessage::ThreadSettings { thread_count } => self.renderer.set_thread_count(thread_count),
    }
  }
}

#[tokio::main]
async fn main() {
  let max_threads = thread::available_parallelism().map_or(DEFAULT_MAX_THREADS, |n| n.get().min(MAX_THREADS_CAP));
  let app_state = Arc::new(AppState::new(max_threads));

  let app = Router::new().route("/ws/stream_fractal", get(ws_handler)).fallback(static_handler).with_state(app_state);

  let addr = "127.0.0.1:3000";
  let listener = tokio::net::TcpListener::bind(addr).await.expect("failed to bind TCP listener");

  println!("Listening on http://{addr}");

  axum::serve(listener, app).await.expect("failed to serve server");
}

async fn ws_handler(ws_upgrade: WebSocketUpgrade, State(app_state): State<Arc<AppState>>) -> impl IntoResponse {
  println!("Connecting to /ws/stream_fractal ...");

  ws_upgrade.on_upgrade(move |socket| async move {
    stream_fractal(socket, &app_state).await;
    println!("Disconnecting from /ws/stream_fractal");
  })
}

async fn stream_fractal(socket: WebSocket, app_state: &AppState) {
  let (client_id, config) = app_state.connect_client();
  let (mut sender, receiver) = socket.split();

  let init_message = ServerMessage::from(config);
  let init_json = serde_json::to_string(&init_message).expect("failed to serialize server init message");
  if let Err(e) = sender.send(Message::Text(init_json.into())).await {
    eprintln!("Error sending init message: {e}");
  } else {
    tokio::select! {
      () = handle_incoming_messages(receiver, app_state, client_id) => {},
      () = send_frames(sender, app_state, client_id) => {},
    }
  }

  app_state.pause_if_active(client_id);
}

async fn handle_incoming_messages(mut receiver: SplitStream<WebSocket>, app_state: &AppState, client_id: u64) {
  while let Some(message) = receiver.next().await {
    match message {
      Ok(Message::Text(text)) => match serde_json::from_str::<ClientMessage>(&text) {
        Ok(client_message) => {
          if !app_state.handle_message_if_active(client_id, client_message) {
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

async fn send_frames(mut sender: SplitSink<WebSocket, Message>, app_state: &AppState, client_id: u64) {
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
  use std::time::Instant;

  use super::*;
  use crate::server::RenderStrategyDescriptor;

  #[test]
  fn test_client_message_updates_client_size_and_session_handoff_preserves_new_client() {
    let app_state = AppState::new(2);
    let (stale_client_id, _) = app_state.connect_client();
    assert!(app_state.handle_message_if_active(stale_client_id, ClientMessage::Resize { width: 8, height: 8 }));

    // Connecting a newer client resets expected_size to None and marks the previous client stale.
    let (active_client_id, _) = app_state.connect_client();
    let mut stale_last_idle = None;
    assert!(matches!(app_state.snapshot_frame_if_active(stale_client_id, &mut stale_last_idle), FramePoll::Stale));
    assert!(matches!(app_state.snapshot_frame_if_active(active_client_id, &mut stale_last_idle), FramePoll::Pending));

    assert!(app_state.handle_message_if_active(active_client_id, ClientMessage::Resize { width: 4, height: 4 }));
    assert!(app_state.handle_message_if_active(active_client_id, ClientMessage::ThreadSettings { thread_count: 1 }));
    assert!(app_state.handle_message_if_active(
      active_client_id,
      ClientMessage::RenderSettings {
        max_iterations: 64,
        strategy: RenderStrategyDescriptor::FloodFillDepthFirst,
        pass_mask: PassMask::DEFAULT.bits(),
      },
    ));
    assert_eq!(app_state.session.lock().expect("lock active session").expected_size, Some(Size::new(4, 4)));

    // Stale client messages, frame polls, and disconnect pauses must not affect the newer active session.
    assert!(!app_state.handle_message_if_active(
      stale_client_id,
      ClientMessage::RenderSettings {
        max_iterations: 9_999,
        strategy: RenderStrategyDescriptor::Scanline,
        pass_mask: PassMask::DEFAULT.bits(),
      },
    ));
    assert!(matches!(app_state.snapshot_frame_if_active(stale_client_id, &mut stale_last_idle), FramePoll::Stale));
    app_state.pause_if_active(stale_client_id);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_idle = None;
    let mut completed = false;
    while Instant::now() < deadline {
      if matches!(app_state.snapshot_frame_if_active(active_client_id, &mut last_idle), FramePoll::Ready { .. })
        && last_idle.is_some()
      {
        completed = true;
        break;
      }
      thread::sleep(Duration::from_millis(2));
    }
    assert!(completed);
    let config = app_state.session.lock().expect("lock active session").renderer.config();
    assert_eq!(config.max_iterations, 64);
    assert_eq!(config.thread_count(), 1);
  }
}
