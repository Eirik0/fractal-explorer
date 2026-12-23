use axum::body::to_bytes;

use super::*;

fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
  let mut headers = HeaderMap::new();
  for &(name, value) in pairs {
    let header_name = HeaderName::from_bytes(name.as_bytes()).expect("valid header name");
    let header_value = HeaderValue::from_str(value).expect("valid header value");
    headers.append(header_name, header_value);
  }
  headers
}

#[tokio::test]
async fn apply_security_headers_sets_strict_headers_on_http_and_skips_101() {
  let ok = apply_security_headers(StatusCode::OK.into_response()).await;
  assert_eq!(
    ok.headers().get(header::CONTENT_SECURITY_POLICY).and_then(|v| v.to_str().ok()),
    Some(CONTENT_SECURITY_POLICY)
  );
  assert_eq!(ok.headers().get(&COOP_HEADER).and_then(|v| v.to_str().ok()), Some("same-origin"));
  assert_eq!(ok.headers().get(&COEP_HEADER).and_then(|v| v.to_str().ok()), Some("require-corp"));
  assert_eq!(ok.headers().get(&CORP_HEADER).and_then(|v| v.to_str().ok()), Some("same-origin"));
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
  assert!(upgrade.headers().get(&COOP_HEADER).is_none());
  assert!(upgrade.headers().get(&COEP_HEADER).is_none());
  assert!(upgrade.headers().get(&CORP_HEADER).is_none());
  assert!(upgrade.headers().get(header::X_CONTENT_TYPE_OPTIONS).is_none());
  assert!(upgrade.headers().get(header::REFERRER_POLICY).is_none());
}

#[test]
fn generate_token_is_256_bit_lowercase_hex_and_distinct() {
  let first = generate_token();
  let second = generate_token();
  assert!(is_valid_token(&first));
  assert!(is_valid_token(&second));
  assert_ne!(first, second);
}

#[test]
fn constant_time_eq_single_byte_and_length_mismatches() {
  assert!(constant_time_eq(b"abcdef01", b"abcdef01"));
  assert!(!constant_time_eq(b"abcdef01", b"abcdef0"));
  assert!(!constant_time_eq(b"abcdef01", b"bbcdef01"));
  assert!(!constant_time_eq(b"abcdef01", b"abcdef02"));
}

#[test]
fn launch_bootstrap_sets_scoped_cookie_and_is_single_use() {
  let auth = ServerAuth::new_for_test(3000);
  let host_headers = headers_with(&[("host", "127.0.0.1:3000")]);
  let bad_host_headers = headers_with(&[("host", "evil.example:3000")]);
  let launch_url = auth.mint_launch_url();
  let launch_token =
    launch_url.strip_prefix("http://127.0.0.1:3000/launch?token=").unwrap().to_owned();
  let launch_path: Uri = launch_url.strip_prefix("http://127.0.0.1:3000").unwrap().parse().unwrap();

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

  let valid_with_extra: Uri = format!("/launch?foo=1&token={launch_token}").parse().unwrap();
  let response = auth.handle_launch(&host_headers, &valid_with_extra);
  assert_eq!(response.status(), StatusCode::SEE_OTHER);
  assert_eq!(response.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()), Some("/"));
  assert_eq!(
    response.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
    Some("no-store")
  );
  let set_cookie =
    response.headers().get(header::SET_COOKIE).and_then(|v| v.to_str().ok()).unwrap();
  assert_eq!(
    set_cookie,
    format!("{}={}; HttpOnly; SameSite=Strict; Path=/", auth.cookie_name, auth.session_token)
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
  let evicted_path: Uri =
    first_evicted_url.strip_prefix("http://127.0.0.1:3000").unwrap().parse().unwrap();
  let latest_path: Uri = latest_url.strip_prefix("http://127.0.0.1:3000").unwrap().parse().unwrap();
  assert_eq!(auth.handle_launch(&host_headers, &evicted_path).status(), StatusCode::FORBIDDEN);
  assert_eq!(auth.handle_launch(&host_headers, &latest_path).status(), StatusCode::SEE_OTHER);
}

#[test]
fn health_token_validation_enforces_host_token_and_absent_origin() {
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
async fn unauthorized_http_response_returns_forbidden_hint_and_no_store() {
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
  let body = to_bytes(response.into_body(), 1024).await.unwrap();
  assert_eq!(body.as_ref(), UNAUTHORIZED_HINT.as_bytes());
}

#[test]
fn http_and_websocket_host_origin_and_cookie_validation() {
  let auth = ServerAuth::new_for_test(3000);
  let cookie = format!("{}={}", auth.cookie_name, auth.session_token);

  let valid_http =
    headers_with(&[("host", "127.0.0.1:3000"), ("cookie", &format!("other=1; {cookie}"))]);
  assert!(auth.is_authorized_http(&valid_http));

  // Unrelated non-ASCII sibling-port cookie on 127.0.0.1 must not break session cookie parsing.
  let mut non_ascii_headers = headers_with(&[("host", "127.0.0.1:3000")]);
  let mut cookie_bytes = b"sibling=\xC3\xA9; ".to_vec();
  cookie_bytes.extend_from_slice(cookie.as_bytes());
  non_ascii_headers.append(header::COOKIE, HeaderValue::from_bytes(&cookie_bytes).unwrap());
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

  let valid_websocket = headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", "http://127.0.0.1:3000"),
    ("cookie", &cookie),
  ]);
  assert!(auth.is_authorized_websocket(&valid_websocket));

  assert!(
    !auth
      .is_authorized_websocket(&headers_with(&[("host", "127.0.0.1:3000"), ("cookie", &cookie)]))
  );
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", "http://evil.example"),
    ("cookie", &cookie),
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", "http://127.0.0.1:8080"),
    ("cookie", &cookie),
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3001"),
    ("origin", "http://127.0.0.1:3000"),
    ("cookie", &cookie),
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", "http://127.0.0.1:3000")
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", "http://127.0.0.1:3000"),
    ("cookie", "fractal_token_3000=deadbeef"),
  ])));
}

#[cfg(debug_assertions)]
#[test]
fn dev_proxy_origin_and_token_validation_in_debug_builds() {
  let no_dev_token = ServerAuth::new_for_test(3000);
  assert!(!no_dev_token.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", DEV_PROXY_ORIGIN),
    ("x-fractal-dev-token", "any-token"),
  ])));

  let auth = ServerAuth::new_for_test(3000).with_dev_token("dev-secret-token".to_owned());

  assert!(auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", DEV_PROXY_ORIGIN),
    ("x-fractal-dev-token", "dev-secret-token"),
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", DEV_PROXY_ORIGIN)
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", DEV_PROXY_ORIGIN),
    ("x-fractal-dev-token", "wrong-token"),
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", "http://127.0.0.1:3000"),
    ("x-fractal-dev-token", "dev-secret-token"),
  ])));
  assert!(!auth.is_authorized_websocket(&headers_with(&[
    ("host", "127.0.0.1:3000"),
    ("origin", "http://evil.example"),
    ("x-fractal-dev-token", "dev-secret-token"),
  ])));
}

#[test]
fn server_auth_debug_redacts_all_tokens() {
  let auth = ServerAuth::new_for_test(3000);
  #[cfg(debug_assertions)]
  let auth = auth.with_dev_token("super-secret-dev-token".to_owned());
  let launch_url = auth.mint_launch_url();
  let (_, launch_token) = launch_url.split_once("token=").unwrap();

  let formatted = format!("{auth:?}");
  assert!(formatted.contains("<redacted>"));
  assert!(!formatted.contains(&auth.session_token));
  assert!(!formatted.contains(&auth.health_token));
  assert!(!formatted.contains(launch_token));
  #[cfg(debug_assertions)]
  assert!(!formatted.contains("super-secret-dev-token"));
}
