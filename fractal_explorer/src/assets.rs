use axum::http::{StatusCode, Uri, header};
use axum::response::IntoResponse;
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../fractal-explorer-ui/dist/"]
// Allow this to be missing when running in debug mode
#[cfg_attr(debug_assertions, allow_missing = true)]
struct Assets;

pub async fn static_handler(uri: Uri) -> impl IntoResponse {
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
