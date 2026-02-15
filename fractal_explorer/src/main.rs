mod api;
mod renderer;
mod thread_worker;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{StatusCode, Uri, header};
use axum::response::IntoResponse;
use axum::routing::get;
use futures::sink::SinkExt;
use futures::stream::{SplitSink, SplitStream, StreamExt};
use rust_embed::RustEmbed;

use self::api::ResizeEvent;
use self::renderer::{RenderParameters, Renderer};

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
  let app_state = Arc::new(AppState { renderer: Renderer::new(), is_streaming: AtomicBool::new(false) });

  let app = Router::new().route("/ws/stream_fractal", get(ws_handler)).fallback(static_handler).with_state(app_state);

  let addr = "127.0.0.1:3000";
  let listener = tokio::net::TcpListener::bind(addr).await.expect("failed to bind TCP listener");

  println!("Listening on http://{addr}");

  axum::serve(listener, app).await.expect("failed to serve server");
}

// --- WebSocket Handler ---
async fn ws_handler(ws_upgrade: WebSocketUpgrade, State(app_state): State<Arc<AppState>>) -> impl IntoResponse {
  println!("Connecting to /ws/stream_fractal ...");
  if app_state.is_streaming.swap(true, Ordering::SeqCst) {
    println!("Error: Only one client allowed");
    return (StatusCode::SERVICE_UNAVAILABLE, "Only one client allowed").into_response();
  }
  ws_upgrade.on_upgrade(move |socket| async move {
    stream_fractal(socket, app_state).await;
    println!("Disconnecting from /ws/stream_fractal");
  })
}

async fn stream_fractal(socket: WebSocket, app_state: Arc<AppState>) {
  let (sender, mut receiver) = socket.split();

  let mut params = RenderParameters { width: 800, height: 600, max_iterations: 100 };

  // Wait for the client to send the dimensions
  if let Some(Ok(Message::Text(msg))) = receiver.next().await
    && let Ok(resize_event) = serde_json::from_str::<ResizeEvent>(&msg)
  {
    params.width = resize_event.width;
    params.height = resize_event.height;
  }

  println!("Beginning rendering ...");
  app_state.renderer.render(params);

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
      Ok(Message::Text(msg)) => {
        if let Ok(resize_event) = serde_json::from_str::<ResizeEvent>(&msg) {
          let params = RenderParameters { width: resize_event.width, height: resize_event.height, max_iterations: 100 };
          app_state.renderer.interrupt();
          app_state.renderer.render(params);
        }
      }
      Err(e) => {
        println!("Error receiving message: {e}");
        break;
      }
      _ => {}
    }
  }
}

async fn send_frames(mut sender: SplitSink<WebSocket, Message>, app_state: Arc<AppState>) {
  let mut interval = tokio::time::interval(Duration::from_millis(33)); // 30 fps
  loop {
    interval.tick().await;
    let buffer = app_state.renderer.image_buffer();
    let mut data = Vec::with_capacity(buffer.len() * 4);
    for pixel in buffer.iter() {
      data.extend_from_slice(&pixel.load(Ordering::Relaxed).to_le_bytes());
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
