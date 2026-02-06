mod renderer;

use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::Router;
use axum::extract::Path;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use rust_embed::RustEmbed;

use self::renderer::{ImageBuffer, Renderer};

#[derive(RustEmbed)]
#[folder = "../fractal-explorer-ui/dist/"]
// Allow this to be missing when running in debug mode
#[cfg_attr(debug_assertions, allow_missing = true)]
struct Assets;

#[tokio::main]
async fn main() -> std::io::Result<()> {
  // --- 1. Setup and start the Renderer ---
  let renderer = Renderer::new();
  renderer.render();

  // --- 2. Setup the Web Server ---
  let app = Router::new()
    .route("/", get(index_handler))
    // TODO: consider fallback
    .route("/*file", get(static_handler))
    .route(
      "/ws/stream_fractal",
      get(move |ws_upgrade: WebSocketUpgrade| {
        // Clone handles for the specific connection
        let stream_buffer = renderer.buffer.clone();
        async move { ws_upgrade.on_upgrade(move |socket| stream_fractal(socket, stream_buffer)) }
      }),
    );

  let addr = "127.0.0.1:3000";
  let listener = tokio::net::TcpListener::bind(addr).await?;
  println!("Listening on http://{addr}");
  axum::serve(listener, app).await
}

// --- Index Handler ---
async fn index_handler() -> impl IntoResponse {
  match Assets::get("index.html") {
    Some(content) => Html(content.data).into_response(),
    None => (StatusCode::NOT_FOUND, "index.html not found").into_response(),
  }
}

// --- Static File Handler ---
async fn static_handler(Path(path): Path<String>) -> impl IntoResponse {
  match Assets::get(&path) {
    Some(content) => {
      let mime = get_mime_type(&path);
      ([(header::CONTENT_TYPE, mime)], content.data.into_owned()).into_response()
    }
    None => (StatusCode::NOT_FOUND, format!("File '{path}' not found")).into_response(),
  }
}

fn get_mime_type(path: &str) -> &'static str {
  let extension = path.rfind('.').map_or("", |idx| &path[idx + 1..]);
  match extension {
    "css" => "text/css",
    "js" => "text/javascript",
    _ => "application/octet-stream",
  }
}

// --- WebSocket Handler ---
async fn stream_fractal(mut socket: WebSocket, buffer: ImageBuffer) {
  // Poll at ~30 FPS (33ms)
  let mut interval = tokio::time::interval(Duration::from_millis(33));

  loop {
    interval.tick().await;
    let data: Vec<u8> = buffer.iter().map(|x| x.load(Ordering::Relaxed)).collect();
    if socket.send(Message::Binary(data)).await.is_err() {
      break;
    }
  }
}
