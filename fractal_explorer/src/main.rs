mod api;
mod cartesian_space;
mod fractals;
mod palette;
mod renderer;
mod safe_image;
mod thread_worker;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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

use self::api::{ClientMessage, ImageDimensions};
use self::renderer::Renderer;
use crate::cartesian_space::{Point, Size};

#[derive(RustEmbed)]
#[folder = "../fractal-explorer-ui/dist/"]
// Allow this to be missing when running in debug mode
#[cfg_attr(debug_assertions, allow_missing = true)]
struct Assets;

struct AppState {
  renderer: Renderer,
  is_streaming: AtomicBool,
}

#[tokio::main]
async fn main() -> () {
  let app_state = Arc::new(AppState { renderer: Renderer::spawn(), is_streaming: AtomicBool::new(false) });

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
  if app_state.is_streaming.swap(true, Ordering::SeqCst) {
    println!("Error: Only one client allowed");
    return (StatusCode::SERVICE_UNAVAILABLE, "Only one client allowed").into_response();
  }
  ws_upgrade.on_upgrade(move |socket| async move {
    stream_fractal(socket, app_state, image_dimensions).await;
    println!("Disconnecting from /ws/stream_fractal");
  })
}

async fn stream_fractal(socket: WebSocket, app_state: Arc<AppState>, params: ImageDimensions) {
  let (sender, receiver) = socket.split();

  println!("Beginning rendering ...");
  let app_state_clone = app_state.clone();
  tokio::task::spawn_blocking(move || {
    app_state_clone.renderer.set_size(params.into());
  })
  .await
  .expect("failed to spawn blocking render task");

  tokio::select! {
    () = handle_incoming_messages(receiver, app_state.clone()) => {},
    () = send_frames(sender, app_state.clone()) => {},
  }

  app_state.renderer.interrupt();
  app_state.is_streaming.store(false, Ordering::SeqCst);
}

async fn handle_incoming_messages(mut receiver: SplitStream<WebSocket>, app_state: Arc<AppState>) {
  while let Some(msg) = receiver.next().await {
    match msg {
      Ok(Message::Text(msg)) => match serde_json::from_str::<ClientMessage>(&msg) {
        Ok(message) => handle_client_message(app_state.clone(), message).await,
        Err(e) => println!("Error parsing message: {e}"),
      },
      Err(e) => println!("Error receiving message: {e}"),
      _ => {}
    }
  }
}

async fn handle_client_message(app_state: Arc<AppState>, message: ClientMessage) {
  match message {
    ClientMessage::Resize { width, height } => {
      tokio::task::spawn_blocking(move || {
        app_state.renderer.set_size(Size { width, height });
      })
      .await
      .expect("failed to spawn blocking render task");
    }
    ClientMessage::Pan { dx, dy } => {
      tokio::task::spawn_blocking(move || {
        app_state.renderer.pan(Point { x: dx, y: dy });
      })
      .await
      .expect("failed to spawn blocking render task");
    }
    ClientMessage::Zoom { x, y, delta } => {
      tokio::task::spawn_blocking(move || {
        app_state.renderer.zoom(Point { x, y }, delta);
      })
      .await
      .expect("failed to spawn blocking render task");
    }
  }
}

async fn send_frames(mut sender: SplitSink<WebSocket, Message>, app_state: Arc<AppState>) {
  let mut interval = tokio::time::interval(Duration::from_millis(33)); // 30 fps
  loop {
    interval.tick().await;
    let image = app_state.renderer.image();
    let buffer = image.buffer();
    let mut data = Vec::with_capacity(buffer.len() * 4);
    for pixel in buffer {
      data.extend_from_slice(&pixel.to_le_bytes());
    }
    if let Err(e) = sender.send(Message::Binary(data.into())).await {
      println!("Error sending message: {e}");
      break;
    }
  }
}

// --- Static File Handler ---
async fn static_handler(uri: Uri) -> impl IntoResponse {
  let mut path = uri.path().trim_start_matches('/').to_string();
  if path.is_empty() {
    path = "index.html".to_string();
  }
  match Assets::get(&path) {
    Some(content) => ([(header::CONTENT_TYPE, mime_type(&path))], content.data.into_owned()).into_response(),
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
