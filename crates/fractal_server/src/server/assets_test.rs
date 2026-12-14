use super::*;

#[test]
fn mime_type_known_and_uppercase_extensions() {
  assert_eq!(mime_type("index.html"), "text/html");
  assert_eq!(mime_type("assets/style.css"), "text/css");
  assert_eq!(mime_type("assets/client.worker.js"), "text/javascript");
  assert_eq!(mime_type("config.json"), "application/json");
  assert_eq!(mime_type("site.webmanifest"), "application/manifest+json");
  assert_eq!(mime_type("icons/logo.svg"), "image/svg+xml");
  assert_eq!(mime_type("icons/LOGO.SVG"), "image/svg+xml");
  assert_eq!(mime_type("icons/icon.png"), "image/png");
  assert_eq!(mime_type("FAVICON.ICO"), "image/x-icon");
  assert_eq!(mime_type("fonts/inter.woff2"), "font/woff2");
  assert_eq!(mime_type("pkg/kernel.wasm"), "application/wasm");
}

#[test]
fn mime_type_unknown_missing_or_dotfile_extensions() {
  assert_eq!(mime_type("archive.bin"), "application/octet-stream");
  assert_eq!(mime_type("LICENSE"), "application/octet-stream");
  assert_eq!(mime_type("assets.v1/LICENSE"), "application/octet-stream");
  assert_eq!(mime_type(".css"), "application/octet-stream");
  assert_eq!(mime_type("trailing."), "application/octet-stream");
}

#[tokio::test]
async fn static_handler_missing_file_returns_not_found() {
  let uri = Uri::from_static("/missing-asset.js");
  let response = static_handler(uri).await.into_response();
  assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[cfg(not(feature = "embed-assets"))]
#[tokio::test]
async fn static_handler_root_without_embed_returns_not_found() {
  let response = static_handler(Uri::from_static("/")).await.into_response();
  assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[cfg(feature = "embed-assets")]
#[tokio::test]
async fn static_handler_root_with_embed_serves_index_html() {
  let response = static_handler(Uri::from_static("/")).await.into_response();
  assert_eq!(response.status(), StatusCode::OK);
  assert_eq!(
    response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
    Some("text/html")
  );
}
