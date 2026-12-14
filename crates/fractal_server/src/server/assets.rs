#![cfg_attr(
  feature = "embed-assets",
  expect(
    clippy::same_name_method,
    reason = "RustEmbed derive emits inherent get/iter alongside trait RustEmbed::get/iter"
  )
)]

#[cfg(any(feature = "embed-assets", test))]
use std::ffi::OsStr;
#[cfg(any(feature = "embed-assets", test))]
use std::path::Path;

#[cfg(feature = "embed-assets")]
use axum::http::header;
use axum::http::{StatusCode, Uri};
use axum::response::IntoResponse;
#[cfg(feature = "embed-assets")]
use rust_embed::RustEmbed;

#[cfg(feature = "embed-assets")]
#[derive(RustEmbed)]
#[folder = "../../target/ui-dist/"]
struct Assets;

pub(crate) async fn static_handler(uri: Uri) -> impl IntoResponse {
  let path = uri.path().trim_start_matches('/');
  let path = if path.is_empty() { "index.html" } else { path };

  #[cfg(feature = "embed-assets")]
  if let Some(content) = Assets::get(path) {
    return ([(header::CONTENT_TYPE, mime_type(path))], content.data).into_response();
  }

  (StatusCode::NOT_FOUND, format!("File '{path}' not found")).into_response()
}

#[cfg(any(feature = "embed-assets", test))]
fn mime_type(path: &str) -> &'static str {
  let Some(extension) = Path::new(path).extension().and_then(OsStr::to_str) else {
    return "application/octet-stream";
  };
  match extension.to_ascii_lowercase().as_str() {
    "css" => "text/css",
    "html" => "text/html",
    "ico" => "image/x-icon",
    "js" => "text/javascript",
    "json" => "application/json",
    "png" => "image/png",
    "svg" => "image/svg+xml",
    "wasm" => "application/wasm",
    "webmanifest" => "application/manifest+json",
    "woff2" => "font/woff2",
    _ => "application/octet-stream",
  }
}

#[cfg(test)]
#[path = "assets_test.rs"]
mod tests;
