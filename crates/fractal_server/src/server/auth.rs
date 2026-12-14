use std::collections::VecDeque;
use std::fmt::{self, Write as _};
use std::hint::black_box;
use std::sync::Mutex;

use axum::http::header::{self, HeaderName};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

pub(super) const HEALTH_TOKEN_HEADER_NAME: &str = "x-fractal-health-token";

const TOKEN_BYTES: usize = 32;
const MAX_PENDING_LAUNCH_TOKENS: usize = 8;
const HEALTH_TOKEN_HEADER: HeaderName = HeaderName::from_static(HEALTH_TOKEN_HEADER_NAME);
#[cfg(debug_assertions)]
const DEV_TOKEN_ENV: &str = "FRACTAL_EXPLORER_DEV_TOKEN";
#[cfg(debug_assertions)]
const DEV_PROXY_ORIGIN: &str = "http://127.0.0.1:5173";
#[cfg(debug_assertions)]
const DEV_TOKEN_HEADER: HeaderName = HeaderName::from_static("x-fractal-dev-token");
const UNAUTHORIZED_HINT: &str = "Unauthorized. Open the launch URL printed in the terminal.";
const CONTENT_SECURITY_POLICY: &str =
  "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'";

pub(crate) async fn apply_security_headers(mut response: Response) -> Response {
  if response.status() == StatusCode::SWITCHING_PROTOCOLS {
    return response;
  }
  let headers = response.headers_mut();
  headers
    .insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CONTENT_SECURITY_POLICY));
  headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
  headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
  response
}

pub(crate) struct ServerAuth {
  expected_host: String,
  expected_origin: String,
  cookie_name: String,
  session_token: String,
  health_token: String,
  pending_launch_tokens: Mutex<VecDeque<String>>,
  #[cfg(debug_assertions)]
  dev_token: Option<String>,
}

impl fmt::Debug for ServerAuth {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let pending_count = self.pending_launch_tokens.lock().map(|queue| queue.len());
    let mut debug = f.debug_struct("ServerAuth");
    debug
      .field("expected_host", &self.expected_host)
      .field("expected_origin", &self.expected_origin)
      .field("cookie_name", &self.cookie_name)
      .field("session_token", &"<redacted>")
      .field("health_token", &"<redacted>")
      .field("pending_launch_token_count", &pending_count);
    #[cfg(debug_assertions)]
    {
      debug.field("dev_token", &self.dev_token.as_ref().map(|_| "<redacted>"));
    }
    debug.finish()
  }
}

impl ServerAuth {
  #[must_use]
  pub(crate) fn new(port: u16) -> Self {
    #[cfg(debug_assertions)]
    let dev_token = std::env::var(DEV_TOKEN_ENV).ok().filter(|value| !value.is_empty());
    Self::build(
      port,
      #[cfg(debug_assertions)]
      dev_token,
    )
  }

  #[must_use]
  pub(crate) fn health_token(&self) -> &str {
    &self.health_token
  }

  pub(crate) fn mint_launch_url(&self) -> String {
    let token = generate_token();
    let mut tokens = self.pending_launch_tokens.lock().expect("failed to lock launch tokens");
    if tokens.len() >= MAX_PENDING_LAUNCH_TOKENS {
      tokens.pop_front();
    }
    tokens.push_back(token.clone());
    drop(tokens);
    format!("{}/launch?token={token}", self.expected_origin)
  }

  #[must_use]
  pub(crate) fn is_authorized_health(&self, headers: &HeaderMap) -> bool {
    if !self.is_valid_host(headers) || headers.get(header::ORIGIN).is_some() {
      return false;
    }
    single_header_str(headers, &HEALTH_TOKEN_HEADER)
      .is_some_and(|provided| constant_time_eq(provided.as_bytes(), self.health_token.as_bytes()))
  }

  pub(crate) fn forbidden_health_response() -> Response {
    forbidden_response("Forbidden")
  }

  pub(crate) fn handle_launch(&self, headers: &HeaderMap, uri: &Uri) -> Response {
    if !self.is_valid_host(headers) {
      return forbidden_response("Forbidden");
    }
    let Some(token) = extract_single_query_param(uri.query(), "token") else {
      return forbidden_response("Forbidden");
    };
    if !self.consume_launch_token(token) {
      return forbidden_response("Forbidden");
    }

    let cookie =
      format!("{}={}; HttpOnly; SameSite=Strict; Path=/", self.cookie_name, self.session_token);
    let cookie_value =
      HeaderValue::from_str(&cookie).expect("hex token produces valid Set-Cookie header");
    (
      StatusCode::SEE_OTHER,
      [
        (header::LOCATION, HeaderValue::from_static("/")),
        (header::SET_COOKIE, cookie_value),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
      ],
    )
      .into_response()
  }

  #[must_use]
  pub(crate) fn is_authorized_http(&self, headers: &HeaderMap) -> bool {
    self.is_valid_host(headers) && self.has_valid_session_cookie(headers)
  }

  pub(crate) fn unauthorized_http_response() -> Response {
    forbidden_response(UNAUTHORIZED_HINT)
  }

  #[must_use]
  pub(crate) fn is_authorized_ws(&self, headers: &HeaderMap) -> bool {
    if !self.is_valid_host(headers) {
      return false;
    }
    let Some(origin) = single_header_str(headers, &header::ORIGIN) else {
      return false;
    };
    if origin == self.expected_origin {
      return self.has_valid_session_cookie(headers);
    }
    #[cfg(debug_assertions)]
    if origin == DEV_PROXY_ORIGIN
      && let Some(expected_dev_token) = &self.dev_token
      && let Some(provided) = single_header_str(headers, &DEV_TOKEN_HEADER)
    {
      return constant_time_eq(provided.as_bytes(), expected_dev_token.as_bytes());
    }
    false
  }

  fn build(port: u16, #[cfg(debug_assertions)] dev_token: Option<String>) -> Self {
    Self {
      expected_host: format!("127.0.0.1:{port}"),
      expected_origin: format!("http://127.0.0.1:{port}"),
      cookie_name: format!("fractal_token_{port}"),
      session_token: generate_token(),
      health_token: generate_token(),
      pending_launch_tokens: Mutex::new(VecDeque::with_capacity(MAX_PENDING_LAUNCH_TOKENS)),
      #[cfg(debug_assertions)]
      dev_token,
    }
  }

  fn consume_launch_token(&self, provided: &str) -> bool {
    let mut tokens = self.pending_launch_tokens.lock().expect("failed to lock launch tokens");
    let mut matched_index = None;
    for (index, candidate) in tokens.iter().enumerate() {
      if constant_time_eq(provided.as_bytes(), candidate.as_bytes()) {
        matched_index = Some(index);
      }
    }
    let Some(index) = matched_index else {
      return false;
    };
    tokens.remove(index);
    true
  }

  fn is_valid_host(&self, headers: &HeaderMap) -> bool {
    single_header_str(headers, &header::HOST).is_some_and(|host| host == self.expected_host)
  }

  fn has_valid_session_cookie(&self, headers: &HeaderMap) -> bool {
    let target_name = self.cookie_name.as_bytes();
    let target_value = self.session_token.as_bytes();
    // Parse raw bytes so unrelated non-ASCII sibling-port cookies on 127.0.0.1 do not reject the
    // whole Cookie header.
    for raw_header in headers.get_all(header::COOKIE) {
      for pair in raw_header.as_bytes().split(|&byte| byte == b';') {
        let trimmed = pair.trim_ascii();
        let Some(eq_index) = trimmed.iter().position(|&byte| byte == b'=') else {
          continue;
        };
        let name = trimmed[..eq_index].trim_ascii();
        let value = trimmed[eq_index + 1..].trim_ascii();
        if name == target_name && constant_time_eq(value, target_value) {
          return true;
        }
      }
    }
    false
  }

  #[cfg(test)]
  #[must_use]
  pub(crate) fn new_for_test(port: u16) -> Self {
    Self::build(
      port,
      #[cfg(debug_assertions)]
      None,
    )
  }

  #[cfg(test)]
  #[cfg(debug_assertions)]
  #[must_use]
  pub(crate) fn with_dev_token(mut self, dev_token: String) -> Self {
    self.dev_token = Some(dev_token);
    self
  }

  #[cfg(test)]
  #[must_use]
  pub(crate) fn session_cookie_header(&self) -> String {
    format!("{}={}", self.cookie_name, self.session_token)
  }
}

pub(super) fn is_valid_token(value: &str) -> bool {
  value.len() == TOKEN_BYTES * 2
    && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn generate_token() -> String {
  let mut bytes = [0u8; TOKEN_BYTES];
  getrandom::fill(&mut bytes).expect("OS random generator unavailable");
  let mut encoded = String::with_capacity(TOKEN_BYTES * 2);
  for byte in bytes {
    write!(&mut encoded, "{byte:02x}").expect("write hex byte to String");
  }
  encoded
}

fn constant_time_eq(lhs: &[u8], rhs: &[u8]) -> bool {
  if lhs.len() != rhs.len() {
    return false;
  }
  let mut diff = 0u8;
  for (&left, &right) in lhs.iter().zip(rhs.iter()) {
    diff = black_box(diff | (left ^ right));
  }
  diff == 0
}

fn single_header_str<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
  let mut values = headers.get_all(name).iter();
  let first = values.next()?;
  if values.next().is_some() {
    return None;
  }
  first.to_str().ok()
}

fn extract_single_query_param<'a>(query: Option<&'a str>, target_key: &str) -> Option<&'a str> {
  let mut found = None;
  for pair in query?.split('&') {
    let Some((key, value)) = pair.split_once('=') else {
      continue;
    };
    if key == target_key {
      if found.is_some() {
        return None;
      }
      found = Some(value);
    }
  }
  found
}

fn forbidden_response(body: &'static str) -> Response {
  (
    StatusCode::FORBIDDEN,
    [
      (header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8")),
      (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
    ],
    body,
  )
    .into_response()
}

#[cfg(test)]
mod tests {
  use axum::body::to_bytes;

  use super::*;

  fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for &(name, value) in pairs {
      let header_name = HeaderName::from_bytes(name.as_bytes()).expect("valid header name");
      let header_value = HeaderValue::from_str(value).expect("valid header value");
      let _ = headers.append(header_name, header_value);
    }
    headers
  }

  #[tokio::test]
  async fn test_apply_security_headers_sets_strict_headers_on_http_and_skips_101() {
    let ok = apply_security_headers(StatusCode::OK.into_response()).await;
    assert_eq!(
      ok.headers().get(header::CONTENT_SECURITY_POLICY).and_then(|v| v.to_str().ok()),
      Some(CONTENT_SECURITY_POLICY)
    );
    assert_eq!(
      ok.headers().get(header::X_CONTENT_TYPE_OPTIONS).and_then(|v| v.to_str().ok()),
      Some("nosniff")
    );
    assert_eq!(
      ok.headers().get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
      Some("no-referrer")
    );

    let upgrade = apply_security_headers(StatusCode::SWITCHING_PROTOCOLS.into_response()).await;
    assert!(upgrade.headers().get(header::CONTENT_SECURITY_POLICY).is_none());
    assert!(upgrade.headers().get(header::X_CONTENT_TYPE_OPTIONS).is_none());
    assert!(upgrade.headers().get(header::REFERRER_POLICY).is_none());
  }

  #[test]
  fn test_generate_token_is_256_bit_lowercase_hex_and_distinct() {
    let first = generate_token();
    let second = generate_token();
    assert!(is_valid_token(&first));
    assert!(is_valid_token(&second));
    assert_ne!(first, second);
  }

  #[test]
  fn test_constant_time_eq_single_byte_and_length_mismatches() {
    assert!(constant_time_eq(b"abcdef01", b"abcdef01"));
    assert!(!constant_time_eq(b"abcdef01", b"abcdef0"));
    assert!(!constant_time_eq(b"abcdef01", b"bbcdef01"));
    assert!(!constant_time_eq(b"abcdef01", b"abcdef02"));
  }

  #[test]
  fn test_launch_bootstrap_sets_scoped_cookie_and_is_single_use() {
    let auth = ServerAuth::new_for_test(3000);
    let host_headers = headers_with(&[("host", "127.0.0.1:3000")]);
    let bad_host_headers = headers_with(&[("host", "evil.example:3000")]);
    let launch_url = auth.mint_launch_url();
    let launch_token = launch_url
      .strip_prefix("http://127.0.0.1:3000/launch?token=")
      .expect("launch prefix")
      .to_owned();
    let launch_path: Uri = launch_url
      .strip_prefix("http://127.0.0.1:3000")
      .expect("origin prefix")
      .parse()
      .expect("uri");

    // Wrong host, missing/duplicate token param, or wrong token must fail without consuming pending
    // launch token.
    assert_eq!(auth.handle_launch(&bad_host_headers, &launch_path).status(), StatusCode::FORBIDDEN);
    for invalid_uri in [
      "/launch".to_owned(),
      "/launch?foo=bar".to_owned(),
      "/launch?token=wrong".to_owned(),
      format!("/launch?token={launch_token}&token={launch_token}"),
    ] {
      let uri: Uri = invalid_uri.parse().expect("valid uri");
      assert_eq!(auth.handle_launch(&host_headers, &uri).status(), StatusCode::FORBIDDEN);
    }

    let valid_with_extra: Uri =
      format!("/launch?foo=1&token={launch_token}").parse().expect("valid uri");
    let response = auth.handle_launch(&host_headers, &valid_with_extra);
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()), Some("/"));
    assert_eq!(
      response.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
      Some("no-store")
    );
    let set_cookie = response
      .headers()
      .get(header::SET_COOKIE)
      .and_then(|v| v.to_str().ok())
      .expect("Set-Cookie header");
    assert_eq!(
      set_cookie,
      format!("{}; HttpOnly; SameSite=Strict; Path=/", auth.session_cookie_header())
    );

    assert_eq!(auth.handle_launch(&host_headers, &launch_path).status(), StatusCode::FORBIDDEN);
    assert_ne!(launch_token, auth.session_token);
    let launch_as_cookie = headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("cookie", &format!("fractal_token_3000={launch_token}")),
    ]);
    assert!(!auth.is_authorized_http(&launch_as_cookie));

    // Minting more than MAX_PENDING_LAUNCH_TOKENS evicts the oldest unused token.
    let first_evicted_url = auth.mint_launch_url();
    let mut latest_url = String::new();
    for _ in 0..MAX_PENDING_LAUNCH_TOKENS {
      latest_url = auth.mint_launch_url();
    }
    let evicted_path: Uri = first_evicted_url
      .strip_prefix("http://127.0.0.1:3000")
      .expect("origin prefix")
      .parse()
      .expect("uri");
    let latest_path: Uri = latest_url
      .strip_prefix("http://127.0.0.1:3000")
      .expect("origin prefix")
      .parse()
      .expect("uri");
    assert_eq!(auth.handle_launch(&host_headers, &evicted_path).status(), StatusCode::FORBIDDEN);
    assert_eq!(auth.handle_launch(&host_headers, &latest_path).status(), StatusCode::SEE_OTHER);
  }

  #[test]
  fn test_health_token_validation_enforces_host_token_and_absent_origin() {
    let auth = ServerAuth::new_for_test(3000);
    let health_token = auth.health_token();
    assert_ne!(health_token, auth.session_token);

    assert!(auth.is_authorized_health(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      (HEALTH_TOKEN_HEADER_NAME, health_token),
    ])));
    assert!(!auth.is_authorized_health(&headers_with(&[("host", "127.0.0.1:3000")])));
    assert!(!auth.is_authorized_health(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      (HEALTH_TOKEN_HEADER_NAME, "wrong-token"),
    ])));
    assert!(!auth.is_authorized_health(&headers_with(&[
      ("host", "evil.example:3000"),
      (HEALTH_TOKEN_HEADER_NAME, health_token),
    ])));
    assert!(!auth.is_authorized_health(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://127.0.0.1:3000"),
      (HEALTH_TOKEN_HEADER_NAME, health_token),
    ])));
  }

  #[tokio::test]
  async fn test_unauthorized_http_response_returns_forbidden_hint_and_no_store() {
    let response = ServerAuth::unauthorized_http_response();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
      response.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
      Some("text/plain; charset=utf-8")
    );
    assert_eq!(
      response.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
      Some("no-store")
    );
    let body = to_bytes(response.into_body(), 1024).await.expect("read unauthorized body");
    assert_eq!(body.as_ref(), UNAUTHORIZED_HINT.as_bytes());
  }

  #[test]
  fn test_http_and_ws_host_origin_and_cookie_validation() {
    let auth = ServerAuth::new_for_test(3000);
    let cookie = auth.session_cookie_header();

    let valid_http =
      headers_with(&[("host", "127.0.0.1:3000"), ("cookie", &format!("other=1; {cookie}"))]);
    assert!(auth.is_authorized_http(&valid_http));

    // Unrelated non-ASCII sibling-port cookie on 127.0.0.1 must not break session cookie parsing.
    let mut non_ascii_headers = headers_with(&[("host", "127.0.0.1:3000")]);
    let mut cookie_bytes = b"sibling=\xC3\xA9; ".to_vec();
    cookie_bytes.extend_from_slice(cookie.as_bytes());
    let _ = non_ascii_headers.append(
      header::COOKIE,
      HeaderValue::from_bytes(&cookie_bytes).expect("valid obs-text cookie"),
    );
    assert!(auth.is_authorized_http(&non_ascii_headers));

    assert!(!auth.is_authorized_http(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("cookie", &format!("fractal_token_3001={}", auth.session_token)),
    ])));
    assert!(!auth.is_authorized_http(&headers_with(&[("host", "127.0.0.1:3000")])));
    assert!(
      !auth.is_authorized_http(&headers_with(&[("host", "localhost:3000"), ("cookie", &cookie)]))
    );
    assert!(!auth.is_authorized_http(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("host", "127.0.0.1:3000"),
      ("cookie", &cookie),
    ])));

    let valid_ws = headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://127.0.0.1:3000"),
      ("cookie", &cookie),
    ]);
    assert!(auth.is_authorized_ws(&valid_ws));

    assert!(
      !auth.is_authorized_ws(&headers_with(&[("host", "127.0.0.1:3000"), ("cookie", &cookie)]))
    );
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://evil.example"),
      ("cookie", &cookie),
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://127.0.0.1:8080"),
      ("cookie", &cookie),
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3001"),
      ("origin", "http://127.0.0.1:3000"),
      ("cookie", &cookie),
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://127.0.0.1:3000")
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://127.0.0.1:3000"),
      ("cookie", "fractal_token_3000=deadbeef"),
    ])));
  }

  #[cfg(debug_assertions)]
  #[test]
  fn test_dev_proxy_origin_and_token_validation_in_debug_builds() {
    let no_dev_token = ServerAuth::new_for_test(3000);
    assert!(!no_dev_token.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", DEV_PROXY_ORIGIN),
      ("x-fractal-dev-token", "any-token"),
    ])));

    let auth = ServerAuth::new_for_test(3000).with_dev_token("dev-secret-token".to_owned());

    assert!(auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", DEV_PROXY_ORIGIN),
      ("x-fractal-dev-token", "dev-secret-token"),
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", DEV_PROXY_ORIGIN)
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", DEV_PROXY_ORIGIN),
      ("x-fractal-dev-token", "wrong-token"),
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://127.0.0.1:3000"),
      ("x-fractal-dev-token", "dev-secret-token"),
    ])));
    assert!(!auth.is_authorized_ws(&headers_with(&[
      ("host", "127.0.0.1:3000"),
      ("origin", "http://evil.example"),
      ("x-fractal-dev-token", "dev-secret-token"),
    ])));
  }

  #[test]
  fn test_server_auth_debug_redacts_all_tokens() {
    let auth = ServerAuth::new_for_test(3000);
    #[cfg(debug_assertions)]
    let auth = auth.with_dev_token("super-secret-dev-token".to_owned());
    let launch_url = auth.mint_launch_url();
    let (_, launch_token) = launch_url.split_once("token=").expect("launch url contains token");

    let formatted = format!("{auth:?}");
    assert!(formatted.contains("<redacted>"));
    assert!(!formatted.contains(&auth.session_token));
    assert!(!formatted.contains(&auth.health_token));
    assert!(!formatted.contains(launch_token));
    #[cfg(debug_assertions)]
    assert!(!formatted.contains("super-secret-dev-token"));
  }
}
