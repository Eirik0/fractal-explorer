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
const COOP_HEADER: HeaderName = HeaderName::from_static("cross-origin-opener-policy");
const COEP_HEADER: HeaderName = HeaderName::from_static("cross-origin-embedder-policy");
const CORP_HEADER: HeaderName = HeaderName::from_static("cross-origin-resource-policy");

pub(crate) async fn apply_security_headers(mut response: Response) -> Response {
  if response.status() == StatusCode::SWITCHING_PROTOCOLS {
    return response;
  }
  let headers = response.headers_mut();
  headers
    .insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CONTENT_SECURITY_POLICY));
  headers.insert(COOP_HEADER, HeaderValue::from_static("same-origin"));
  headers.insert(COEP_HEADER, HeaderValue::from_static("require-corp"));
  headers.insert(CORP_HEADER, HeaderValue::from_static("same-origin"));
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
  pub(crate) fn is_authorized_websocket(&self, headers: &HeaderMap) -> bool {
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
#[path = "auth_test.rs"]
mod tests;
