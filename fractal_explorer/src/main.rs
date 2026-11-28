//! A concurrent fractal explorer backend server.
//!
//! This application renders fractals using a custom thread pool and streams the frames to a web client via `WebSockets`. It
//! supports interactive panning and zooming.

mod api;
mod assets;
mod cartesian_space;
mod fractals;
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
use self::render::RenderHandle;
use crate::cartesian_space::{Point, Size};

const DEFAULT_MAX_THREADS: usize = 8;
const MAX_THREADS_CAP: usize = 128;

struct AppState {
  renderer: RenderHandle,
  active_client_id: AtomicU64,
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
    return;
  }

  tokio::select! {
    () = handle_incoming_messages(receiver, app_state, client_id) => {},
    () = send_frames(sender, app_state, client_id) => {},
  }

  if app_state.active_client_id.load(Ordering::SeqCst) == client_id {
    app_state.renderer.pause();
  }
}

async fn handle_incoming_messages(mut receiver: SplitStream<WebSocket>, app_state: &AppState, client_id: u64) {
  while let Some(message) = receiver.next().await {
    if app_state.active_client_id.load(Ordering::SeqCst) != client_id {
      break;
    }
    match message {
      Ok(Message::Text(text)) => match serde_json::from_str::<ClientMessage>(&text) {
        Ok(client_message) => handle_client_message(&app_state.renderer, client_message),
        Err(e) => eprintln!("Error parsing message: {e}"),
      },
      Err(e) => eprintln!("Error receiving message: {e}"),
      _ => {}
    }
  }
}

fn handle_client_message(renderer: &RenderHandle, client_message: ClientMessage) {
  match client_message {
    ClientMessage::Resize { width, height } => {
      if width > 0 && height > 0 {
        renderer.set_size(Size { width, height });
      }
    }
    ClientMessage::Pan { dx, dy } => renderer.pan(Point { x: dx, y: dy }),
    ClientMessage::Zoom { x, y, delta } => renderer.zoom(Point { x, y }, delta),
    ClientMessage::ResetView => renderer.reset_view(),
    ClientMessage::FractalSettings { fractal } => renderer.set_fractal_settings(fractal.into()),
    ClientMessage::RenderSettings { max_iterations } => renderer.set_render_settings(max_iterations),
    ClientMessage::ColorSettings { palette } => renderer.set_color_settings(palette.into()),
    ClientMessage::ThreadSettings { thread_count } => renderer.set_thread_count(thread_count),
    ClientMessage::IndicatorSettings { render_indicator } => renderer.set_render_indicator(render_indicator),
  }
}

async fn send_frames(mut sender: SplitSink<WebSocket, Message>, app_state: &AppState, client_id: u64) {
  let mut interval = tokio::time::interval(Duration::from_millis(33)); // 30 fps
  interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
  let mut last_idle_state = u64::MAX;

  loop {
    let _ = interval.tick().await;
    if app_state.active_client_id.load(Ordering::SeqCst) != client_id {
      break;
    }

    let state = app_state.renderer.render_state();
    if state.is_multiple_of(2) {
      if state == last_idle_state {
        continue;
      }
      last_idle_state = state;
    }

    let image = app_state.renderer.image();
    let buffer = image.buffer();
    let mut frame_data = vec![0u8; buffer.len() * 4];
    let (chunks, _) = frame_data.as_chunks_mut::<4>();
    for (pixel, dst) in buffer.iter().zip(chunks) {
      *dst = pixel.load(Ordering::Relaxed).to_le_bytes();
    }
    if let Err(e) = sender.send(Message::Binary(frame_data.into())).await {
      eprintln!("Error sending message: {e}");
      break;
    }
  }
}
