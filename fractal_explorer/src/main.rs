//! A concurrent fractal explorer backend server.
//!
//! This application renders fractals using a custom thread pool and streams the frames to a web client via `WebSockets`. It
//! supports interactive panning and zooming.

mod api;
mod cartesian_space;
mod fractals;
mod palette;
mod render;
mod safe_image;
mod thread_worker;

use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{StatusCode, Uri, header};
use axum::response::IntoResponse;
use axum::routing::get;
use futures::sink::SinkExt;
use futures::stream::{SplitSink, SplitStream, StreamExt};
use rust_embed::RustEmbed;

use self::api::{ClientMessage, ImageDimensions, ServerInit};
use self::render::RenderHandle;
use crate::cartesian_space::{Point, Size};

#[derive(RustEmbed)]
#[folder = "../fractal-explorer-ui/dist/"]
// Allow this to be missing when running in debug mode
#[cfg_attr(debug_assertions, allow_missing = true)]
struct Assets;

struct AppState {
  renderer: RenderHandle,
  max_threads: usize,
  is_streaming: AtomicBool,
}

#[tokio::main]
async fn main() {
  let max_threads = thread::available_parallelism().map_or(1, NonZeroUsize::get);
  let app_state =
    Arc::new(AppState { renderer: RenderHandle::new(max_threads), max_threads, is_streaming: AtomicBool::new(false) });

  let app = Router::new().route("/ws/stream_fractal", get(ws_handler)).fallback(static_handler).with_state(app_state);

  let addr = "127.0.0.1:3000";
  let listener = tokio::net::TcpListener::bind(addr).await.expect("failed to bind TCP listener");

  println!("Listening on http://{addr}");

  axum::serve(listener, app).await.expect("failed to serve server");
}

// --- WebSocket Handler ---
async fn ws_handler(
  ws_upgrade: WebSocketUpgrade,
  State(app_state): State<Arc<AppState>>,
  Query(image_dimensions): Query<ImageDimensions>,
) -> impl IntoResponse {
  println!("Connecting to /ws/stream_fractal ...");
  // TODO: replace existing client if a new one connects
  if app_state.is_streaming.swap(true, Ordering::SeqCst) {
    eprintln!("Error: Only one client allowed");
    return (StatusCode::SERVICE_UNAVAILABLE, "Only one client allowed").into_response();
  }
  ws_upgrade.on_upgrade(move |socket| async move {
    stream_fractal(socket, &app_state, image_dimensions).await;
    println!("Disconnecting from /ws/stream_fractal");
  })
}

async fn stream_fractal(socket: WebSocket, app_state: &AppState, dimensions: ImageDimensions) {
  let (mut sender, receiver) = socket.split();

  let max_threads = app_state.max_threads;
  let init_json = serde_json::to_string(&ServerInit { max_threads }).expect("failed to serialize server init message");
  if let Err(e) = sender.send(Message::Text(init_json.into())).await {
    eprintln!("Error sending init message: {e}");
    app_state.is_streaming.store(false, Ordering::SeqCst);
    return;
  }

  println!("Beginning rendering ...");
  app_state.renderer.set_thread_count(max_threads);
  app_state.renderer.set_size(dimensions.into());

  tokio::select! {
    () = handle_incoming_messages(receiver, app_state) => {},
    () = send_frames(sender, app_state) => {},
  }

  app_state.renderer.pause();
  app_state.is_streaming.store(false, Ordering::SeqCst);
}

async fn handle_incoming_messages(mut receiver: SplitStream<WebSocket>, app_state: &AppState) {
  while let Some(message) = receiver.next().await {
    match message {
      Ok(Message::Text(text)) => match serde_json::from_str::<ClientMessage>(&text) {
        Ok(client_message) => handle_client_message(app_state, client_message),
        Err(e) => eprintln!("Error parsing message: {e}"),
      },
      Err(e) => eprintln!("Error receiving message: {e}"),
      _ => {}
    }
  }
}

fn handle_client_message(app_state: &AppState, client_message: ClientMessage) {
  match client_message {
    ClientMessage::Resize { width, height } => app_state.renderer.set_size(Size { width, height }),
    ClientMessage::Pan { dx, dy } => app_state.renderer.pan(Point { x: dx, y: dy }),
    ClientMessage::Zoom { x, y, delta } => app_state.renderer.zoom(Point { x, y }, delta),
    ClientMessage::FractalSettings { fractal } => app_state.renderer.set_fractal_settings(fractal.into()),
    ClientMessage::RenderSettings { max_iterations } => app_state.renderer.set_render_settings(max_iterations),
    ClientMessage::ColorSettings { palette } => app_state.renderer.set_color_settings(palette.into()),
    ClientMessage::ThreadSettings { thread_count } => app_state.renderer.set_thread_count(thread_count),
  }
}

async fn send_frames(mut sender: SplitSink<WebSocket, Message>, app_state: &AppState) {
  let mut interval = tokio::time::interval(Duration::from_millis(33)); // 30 fps
  loop {
    // TODO: replace interval and remove time dependency
    let _ = interval.tick().await;
    let image = app_state.renderer.image();
    let buffer = image.buffer();
    let mut frame_data = Vec::with_capacity(buffer.len() * 4);
    for pixel in buffer {
      frame_data.extend_from_slice(&pixel.to_le_bytes());
    }
    if let Err(e) = sender.send(Message::Binary(frame_data.into())).await {
      eprintln!("Error sending message: {e}");
      break;
    }
  }
}

// --- Static File Handler ---
async fn static_handler(uri: Uri) -> impl IntoResponse {
  let path = uri.path().trim_start_matches('/');
  let path = if path.is_empty() { "index.html" } else { path };

  match Assets::get(path) {
    Some(content) => ([(header::CONTENT_TYPE, mime_type(path))], content.data.into_owned()).into_response(),
    None => (StatusCode::NOT_FOUND, format!("File '{path}' not found")).into_response(),
  }
}

fn mime_type(path: &str) -> &'static str {
  let extension = path.rfind('.').map_or("", |idx| &path[idx + 1..]);
  match extension {
    "css" => "text/css",
    "js" => "text/javascript",
    "html" => "text/html",
    _ => "application/octet-stream",
  }
}
