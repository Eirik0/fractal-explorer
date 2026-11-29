//! A concurrent fractal explorer backend server.
//!
//! This application renders fractals using a custom thread pool and streams the frames to a web client via `WebSockets`. It
//! supports interactive panning and zooming.

mod api;
mod assets;
mod cartesian_space;
mod fractals;
mod frame_encoder;
mod palette;
mod render;
mod safe_image;
mod thread_worker;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use futures::sink::SinkExt;
use futures::stream::{SplitSink, SplitStream, StreamExt};

use self::api::{ClientMessage, ServerInit};
use self::assets::static_handler;
use self::cartesian_space::{Point, Size};
use self::frame_encoder::encode_frame;
use self::render::RenderHandle;

const DEFAULT_MAX_THREADS: usize = 8;
const MAX_THREADS_CAP: usize = 128;
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

#[derive(Debug)]
struct AppState {
  renderer: RenderHandle,
  active_client_id: AtomicU64,
}

#[derive(Debug, Default)]
struct ClientSize {
  packed: AtomicU64,
}

impl ClientSize {
  #[expect(clippy::cast_possible_truncation)]
  fn load(&self) -> Option<Size<u32>> {
    let raw = self.packed.load(Ordering::Acquire);
    if raw == 0 {
      return None;
    }
    Some(Size::new((raw >> 32) as u32, raw as u32))
  }

  fn store(&self, size: Size<u32>) {
    assert!(size.width > 0 && size.height > 0, "client resize dimensions must be non-zero");
    let raw = (u64::from(size.width) << 32) | u64::from(size.height);
    self.packed.store(raw, Ordering::Release);
  }
}

#[tokio::main]
async fn main() {
  let max_threads = thread::available_parallelism().map_or(DEFAULT_MAX_THREADS, |n| n.get().min(MAX_THREADS_CAP));
  let app_state = Arc::new(AppState { renderer: RenderHandle::new(max_threads), active_client_id: AtomicU64::new(0) });

  let app = Router::new().route("/ws/stream_fractal", get(ws_handler)).fallback(static_handler).with_state(app_state);

  let addr = "127.0.0.1:3000";
  let listener = tokio::net::TcpListener::bind(addr).await.expect("failed to bind TCP listener");

  println!("Listening on http://{addr}");

  axum::serve(listener, app).await.expect("failed to serve server");
}

async fn ws_handler(ws_upgrade: WebSocketUpgrade, State(app_state): State<Arc<AppState>>) -> impl IntoResponse {
  println!("Connecting to /ws/stream_fractal ...");
  let client_id = app_state.active_client_id.fetch_add(1, Ordering::SeqCst) + 1;

  ws_upgrade.on_upgrade(move |socket| async move {
    stream_fractal(socket, &app_state, client_id).await;
    println!("Disconnecting from /ws/stream_fractal");
  })
}

async fn stream_fractal(socket: WebSocket, app_state: &AppState, client_id: u64) {
  let (mut sender, receiver) = socket.split();

  let init_message = ServerInit::from(app_state.renderer.config());
  let init_json = serde_json::to_string(&init_message).expect("failed to serialize server init message");
  if let Err(e) = sender.send(Message::Text(init_json.into())).await {
    eprintln!("Error sending init message: {e}");
  } else {
    let client_size = ClientSize::default();
    tokio::select! {
      () = handle_incoming_messages(receiver, app_state, client_id, &client_size) => {},
      () = send_frames(sender, app_state, client_id, &client_size) => {},
    }
  }

  pause_if_active_client(app_state, client_id);
}

fn pause_if_active_client(app_state: &AppState, client_id: u64) {
  if app_state.active_client_id.load(Ordering::SeqCst) == client_id {
    app_state.renderer.pause();
  }
}

async fn handle_incoming_messages(
  mut receiver: SplitStream<WebSocket>,
  app_state: &AppState,
  client_id: u64,
  client_size: &ClientSize,
) {
  while let Some(message) = receiver.next().await {
    if app_state.active_client_id.load(Ordering::SeqCst) != client_id {
      break;
    }
    match message {
      Ok(Message::Text(text)) => match serde_json::from_str::<ClientMessage>(&text) {
        Ok(client_message) => handle_client_message(&app_state.renderer, client_size, client_message),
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

fn handle_client_message(renderer: &RenderHandle, client_size: &ClientSize, client_message: ClientMessage) {
  match client_message {
    ClientMessage::Resize { width, height } => {
      let size = Size { width, height };
      client_size.store(size);
      renderer.set_size(size);
    }
    ClientMessage::Pan { dx, dy } => renderer.pan(Point { x: dx, y: dy }),
    ClientMessage::Zoom { x, y, delta } => renderer.zoom(Point { x, y }, delta),
    ClientMessage::ResetView => renderer.reset_view(),
    ClientMessage::FractalSettings { fractal } => renderer.set_fractal_settings(fractal.into()),
    ClientMessage::RenderSettings { max_iterations, strategy } => {
      renderer.set_render_settings(max_iterations, strategy.into());
    }
    ClientMessage::ColorSettings { palette } => renderer.set_color_settings(palette.into()),
    ClientMessage::ThreadSettings { thread_count } => renderer.set_thread_count(thread_count),
  }
}

async fn send_frames(
  mut sender: SplitSink<WebSocket, Message>,
  app_state: &AppState,
  client_id: u64,
  client_size: &ClientSize,
) {
  let mut interval = tokio::time::interval(FRAME_INTERVAL);
  interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
  let mut last_idle_render_id = None;

  loop {
    let _ = interval.tick().await;
    if app_state.active_client_id.load(Ordering::SeqCst) != client_id {
      break;
    }

    let Some(expected_size) = client_size.load() else {
      continue;
    };
    let Some(snapshot) = app_state.renderer.snapshot_frame(expected_size, &mut last_idle_render_id) else {
      continue;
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
  use std::path::Path;
  use std::time::Instant;

  use super::*;

  fn collect_rs_files(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("read src directory");
    for entry in entries {
      let path = entry.expect("directory entry").path();
      if path.is_dir() {
        collect_rs_files(&path, files);
      } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
        files.push(path);
      }
    }
  }

  fn strip_line_comment(line: &str) -> &str {
    line.split_once("//").map_or(line, |(code, _)| code)
  }

  #[test]
  fn test_strict_unidirectional_module_layering() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut rs_files = Vec::new();
    collect_rs_files(&src_dir, &mut rs_files);

    let core_prefixes = ["cartesian_space", "fractals", "palette", "render", "safe_image", "thread_worker"];
    let foundational_prefixes = ["cartesian_space", "palette", "safe_image", "thread_worker"];
    let forbidden_core = ["serde", "axum", "crate::api", "crate::assets", "crate::frame_encoder"];
    let forbidden_foundational = ["crate::fractals", "crate::render"];

    for path in rs_files {
      assert_ne!(path.file_name().and_then(|n| n.to_str()), Some("mod.rs"), "mod.rs is forbidden: {}", path.display());
      let rel = path.strip_prefix(&src_dir).expect("under src").to_string_lossy().replace('\\', "/");
      let source = std::fs::read_to_string(&path).expect("read rust source");

      if core_prefixes.iter().any(|prefix| rel.starts_with(prefix)) {
        for (line_num, raw_line) in source.lines().enumerate() {
          let code = strip_line_comment(raw_line);
          for banned in forbidden_core {
            assert!(!code.contains(banned), "Law 3 violation in {rel}:{}: references `{banned}`", line_num + 1);
          }
        }
      }

      if foundational_prefixes.iter().any(|prefix| rel.starts_with(prefix)) {
        for (line_num, raw_line) in source.lines().enumerate() {
          let code = strip_line_comment(raw_line);
          for banned in forbidden_foundational {
            assert!(!code.contains(banned), "Law 3 upward dependency in {rel}:{}: references `{banned}`", line_num + 1);
          }
        }
      }
    }
  }

  #[test]
  fn test_client_message_updates_client_size_and_session_handoff_preserves_new_client() {
    let app_state = AppState { renderer: RenderHandle::new(2), active_client_id: AtomicU64::new(2) };
    let client_size = ClientSize::default();
    assert_eq!(client_size.load(), None);

    handle_client_message(&app_state.renderer, &client_size, ClientMessage::Resize { width: 4, height: 4 });
    handle_client_message(&app_state.renderer, &client_size, ClientMessage::ThreadSettings { thread_count: 1 });
    handle_client_message(
      &app_state.renderer,
      &client_size,
      ClientMessage::RenderSettings { max_iterations: 64, strategy: api::RenderStrategyDescriptor::FloodFillDepthFirst },
    );
    assert_eq!(client_size.load(), Some(Size::new(4, 4)));

    pause_if_active_client(&app_state, 1);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut last_idle = None;
    let mut completed = false;
    while Instant::now() < deadline {
      if app_state.renderer.snapshot_frame(Size::new(4, 4), &mut last_idle).is_some() && last_idle.is_some() {
        completed = true;
        break;
      }
      thread::sleep(Duration::from_millis(2));
    }
    assert!(completed);
    assert_eq!(app_state.renderer.config().max_iterations, 64);
    assert_eq!(app_state.renderer.config().thread_count(), 1);
  }
}
