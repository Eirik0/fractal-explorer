use std::net::SocketAddr;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;

const TEST_WEBSOCKET_KEY: &str = "0a1b2c3d4e5f6g7h8i9j0A==";

async fn spawn_test_server_with_auth(
  max_threads: u32,
  build_auth: impl FnOnce(u16) -> ServerAuth,
) -> (SocketAddr, Arc<AppState>, tokio::task::JoinHandle<()>) {
  let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
  let address = listener.local_addr().unwrap();
  let threads = NonZeroU32::new(max_threads).unwrap();
  let app_state = Arc::new(AppState::new(threads, build_auth(address.port()), false));
  let router = build_router(Arc::clone(&app_state));
  let task = tokio::spawn(async move {
    drop(axum::serve(listener, router).await);
  });
  (address, app_state, task)
}

async fn spawn_test_server(
  max_threads: u32,
) -> (SocketAddr, Arc<AppState>, tokio::task::JoinHandle<()>) {
  spawn_test_server_with_auth(max_threads, ServerAuth::new_for_test).await
}

async fn send_http_request(address: SocketAddr, request: &str) -> (TcpStream, String) {
  let mut stream = TcpStream::connect(address).await.unwrap();
  stream.write_all(request.as_bytes()).await.unwrap();

  let mut headers = Vec::new();
  let mut byte = [0u8; 1];
  while !headers.ends_with(b"\r\n\r\n") {
    assert_eq!(stream.read(&mut byte).await.expect("read response header"), 1);
    headers.push(byte[0]);
  }
  let header_str = String::from_utf8(headers).unwrap();
  (stream, header_str)
}

fn mint_launch_path(address: SocketAddr, auth: &ServerAuth) -> String {
  auth.mint_launch_url().strip_prefix(&format!("http://{address}")).unwrap().to_owned()
}

fn mint_session_cookie(address: SocketAddr, auth: &ServerAuth) -> String {
  let uri: Uri = mint_launch_path(address, auth).parse().unwrap();
  let mut headers = HeaderMap::new();
  headers.insert(header::HOST, HeaderValue::from_str(&address.to_string()).unwrap());
  let response = auth.handle_launch(&headers, &uri);
  let set_cookie = response.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
  set_cookie.split(';').next().unwrap().to_owned()
}

async fn connect_websocket(address: SocketAddr, auth: &ServerAuth) -> TcpStream {
  let cookie = mint_session_cookie(address, auth);
  let request = format!(
    "GET /ws/stream_fractal HTTP/1.1\r\n\
     Host: {address}\r\n\
     Origin: http://{address}\r\n\
     Cookie: {cookie}\r\n\
     Upgrade: websocket\r\n\
     Connection: Upgrade\r\n\
     Sec-WebSocket-Key: {TEST_WEBSOCKET_KEY}\r\n\
     Sec-WebSocket-Version: 13\r\n\r\n"
  );
  let (stream, header_str) = send_http_request(address, &request).await;
  assert!(header_str.starts_with("HTTP/1.1 101"), "expected 101 upgrade, got: {header_str}");
  stream
}

fn encode_masked_client_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
  let mask = [0x12u8, 0x34, 0x56, 0x78];
  let mut frame = Vec::with_capacity(payload.len() + 14);
  frame.push((u8::from(fin) << 7) | (opcode & 0x0F));
  if payload.len() < 126 {
    #[expect(clippy::cast_possible_truncation, reason = "payload.len() < 126 fits in u8")]
    frame.push(0x80 | (payload.len() as u8));
  } else if let Ok(len16) = u16::try_from(payload.len()) {
    frame.push(0x80 | 0x7E);
    frame.extend_from_slice(&len16.to_be_bytes());
  } else {
    frame.push(0x80 | 0x7F);
    frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
  }
  frame.extend_from_slice(&mask);
  for (index, &byte) in payload.iter().enumerate() {
    frame.push(byte ^ mask[index % 4]);
  }
  frame
}

async fn read_server_websocket_frame(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
  let mut header = [0u8; 2];
  if stream.read_exact(&mut header).await.is_err() {
    return None;
  }
  let opcode = header[0] & 0x0F;
  let payload_len = match header[1] & 0x7F {
    126 => {
      let mut extended = [0u8; 2];
      stream.read_exact(&mut extended).await.ok()?;
      usize::from(u16::from_be_bytes(extended))
    }
    127 => {
      let mut extended = [0u8; 8];
      stream.read_exact(&mut extended).await.ok()?;
      usize::try_from(u64::from_be_bytes(extended)).ok()?
    }
    len => usize::from(len),
  };
  let mut payload = vec![0u8; payload_len];
  stream.read_exact(&mut payload).await.ok()?;
  Some((opcode, payload))
}

#[tokio::test]
async fn websocket_ignores_out_of_range_messages_without_panicking() {
  let (address, app_state, server_task) = spawn_test_server(2).await;
  let mut stream = connect_websocket(address, app_state.auth()).await;

  let (opcode, init_payload) = read_server_websocket_frame(&mut stream).await.unwrap();
  assert_eq!(opcode, 1);
  assert!(init_payload.starts_with(br#"{"type":"0""#));

  for invalid_payload in [
    r#"{"seq":1,"command":{"type":"0","width":0,"height":100}}"#,
    r#"{"seq":1,"command":{"type":"0","width":16384,"height":16384}}"#,
    r#"{"seq":1,"command":{"type":"4","maxIterations":0,"strategy":"0","passMask":1}}"#,
    r#"{"seq":1,"command":{"type":"4","maxIterations":100,"strategy":"0","passMask":0}}"#,
    r#"{"seq":1,"command":{"type":"5","palette":[{"r":0,"g":0,"b":0,"steps":0}]}}"#,
    "{malformed",
  ] {
    let frame = encode_masked_client_frame(true, 1, invalid_payload.as_bytes());
    stream.write_all(&frame).await.expect("write invalid json frame");
  }

  // Malformed and out-of-window binary FrameAck payloads must be ignored safely.
  for bad_ack in [&[0x01_u8][..], &999_u32.to_le_bytes()[..]] {
    let frame = encode_masked_client_frame(true, 2, bad_ack);
    stream.write_all(&frame).await.expect("write invalid binary ack");
  }

  let valid_resize = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":7,"command":{"type":"0","width":4,"height":4}}"#,
  );
  stream.write_all(&valid_resize).await.unwrap();
  let (frame_opcode, frame_payload) =
    tokio::time::timeout(Duration::from_secs(3), read_server_websocket_frame(&mut stream))
      .await
      .unwrap()
      .unwrap();
  assert_eq!(frame_opcode, 2);
  assert_eq!(u32::from_le_bytes(frame_payload[0..4].try_into().unwrap()), 1);
  assert_eq!(u32::from_le_bytes(frame_payload[8..12].try_into().unwrap()), 7);
  assert_eq!(u32::from_le_bytes(frame_payload[24..28].try_into().unwrap()), 4);
  assert_eq!(u32::from_le_bytes(frame_payload[28..32].try_into().unwrap()), 4);

  server_task.abort();
}

#[tokio::test]
async fn websocket_enforces_frame_ack_back_pressure() {
  let (address, app_state, server_task) = spawn_test_server(2).await;
  let mut stream = connect_websocket(address, app_state.auth()).await;
  drop(read_server_websocket_frame(&mut stream).await.unwrap());

  // Restrict to a single fast pass so each command completes immediately and triggers a frame.
  let fast_render = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":1,"command":{"type":"4","maxIterations":32,"strategy":"0","passMask":64}}"#,
  );
  stream.write_all(&fast_render).await.unwrap();

  let resize = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":2,"command":{"type":"0","width":4,"height":4}}"#,
  );
  stream.write_all(&resize).await.unwrap();
  let (op1, f1) =
    tokio::time::timeout(Duration::from_secs(3), read_server_websocket_frame(&mut stream))
      .await
      .unwrap()
      .unwrap();
  assert_eq!(op1, 2);
  let f1_seq = u32::from_le_bytes(f1[0..4].try_into().unwrap());
  assert_eq!(f1_seq, 1);

  // With 1 unacknowledged frame in flight from render 1, a newer render_id receives strictly 1
  // bounded preemption slot (`MAX_IN_FLIGHT_FRAMES == 2`) so fresh pass-0 frames never stall
  // behind an obsolete multi-megabyte refinement frame, while a 3rd frame stays back-pressured
  // until a matching cumulative binary FrameAck arrives.
  let pan1 = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":3,"command":{"type":"1","pan":{"dx":1.0,"dy":0.0}}}"#,
  );
  stream.write_all(&pan1).await.unwrap();
  let (op2, f2) =
    tokio::time::timeout(Duration::from_secs(3), read_server_websocket_frame(&mut stream))
      .await
      .unwrap()
      .unwrap();
  assert_eq!(op2, 2);
  let f2_seq = u32::from_le_bytes(f2[0..4].try_into().unwrap());
  assert_eq!(f2_seq, 2);

  let pan2 = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":4,"command":{"type":"1","pan":{"dx":1.0,"dy":0.0}}}"#,
  );
  stream.write_all(&pan2).await.unwrap();
  let wrong_ack =
    encode_masked_client_frame(true, 2, &fractal_state::frame_codec::encode_frame_ack(99));
  stream.write_all(&wrong_ack).await.unwrap();
  assert!(
    tokio::time::timeout(Duration::from_millis(60), read_server_websocket_frame(&mut stream))
      .await
      .is_err(),
    "server must hold frame 3 while 2 frames remain unacknowledged"
  );

  // Cumulative FrameAck(2) reaps both in-flight frames and delivers the next render.
  let ack = encode_masked_client_frame(true, 2, &fractal_state::frame_codec::encode_frame_ack(2));
  stream.write_all(&ack).await.unwrap();
  let mut latest_ack_seq = 0_u32;
  while latest_ack_seq < 4 {
    let (op, frame) =
      tokio::time::timeout(Duration::from_secs(3), read_server_websocket_frame(&mut stream))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(op, 2);
    let seq = u32::from_le_bytes(frame[0..4].try_into().unwrap());
    latest_ack_seq = u32::from_le_bytes(frame[8..12].try_into().unwrap());
    let next_ack =
      encode_masked_client_frame(true, 2, &fractal_state::frame_codec::encode_frame_ack(seq));
    stream.write_all(&next_ack).await.unwrap();
  }
  assert_eq!(latest_ack_seq, 4);

  server_task.abort();
}

#[tokio::test]
async fn websocket_session_handoff_evicts_back_pressured_client_and_resets_sequence() {
  let (address, app_state, server_task) = spawn_test_server(2).await;
  let mut stream = connect_websocket(address, app_state.auth()).await;
  drop(read_server_websocket_frame(&mut stream).await.unwrap());

  let fast_render = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":1,"command":{"type":"4","maxIterations":32,"strategy":"0","passMask":64}}"#,
  );
  stream.write_all(&fast_render).await.unwrap();
  let resize = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":6,"command":{"type":"0","width":4,"height":4}}"#,
  );
  stream.write_all(&resize).await.unwrap();
  drop(
    tokio::time::timeout(Duration::from_secs(3), read_server_websocket_frame(&mut stream))
      .await
      .unwrap()
      .unwrap(),
  );

  // `stream` now has 1 unacknowledged frame in flight (parked on `ack_rx.wait_for`); connecting
  // `stream2` must tear down `stream` promptly and reset `acknowledged_seq` to `stream2`'s sequence
  // numbers.
  let mut stream2 = connect_websocket(address, app_state.auth()).await;
  drop(read_server_websocket_frame(&mut stream2).await.unwrap());
  let (close_opcode, close_payload) =
    tokio::time::timeout(Duration::from_secs(3), read_server_websocket_frame(&mut stream))
      .await
      .unwrap()
      .expect("evicted back-pressured WebSocket must receive explicit close frame");
  assert_eq!(close_opcode, 8);
  assert!(close_payload.len() >= 2);
  assert_eq!(u16::from_be_bytes([close_payload[0], close_payload[1]]), WEBSOCKET_CLOSE_SUPERSEDED);
  assert_eq!(std::str::from_utf8(&close_payload[2..]).unwrap(), WEBSOCKET_CLOSE_SUPERSEDED_REASON);

  let same_resize = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":1,"command":{"type":"0","width":4,"height":4}}"#,
  );
  stream2.write_all(&same_resize).await.unwrap();
  let (op_refresh, refresh) =
    tokio::time::timeout(Duration::from_secs(3), read_server_websocket_frame(&mut stream2))
      .await
      .unwrap()
      .unwrap();
  assert_eq!(op_refresh, 2);
  let refresh_ack_seq = u32::from_le_bytes(refresh[8..12].try_into().unwrap());
  let tile_count = u32::from_le_bytes(refresh[44..48].try_into().unwrap());
  assert_eq!(refresh_ack_seq, 1);
  assert_eq!(tile_count, 1);

  server_task.abort();
}

#[tokio::test]
async fn websocket_superseded_client_sending_command_still_receives_close_4000() {
  let (address, app_state, server_task) = spawn_test_server(2).await;
  let mut stream1 = connect_websocket(address, app_state.auth()).await;
  drop(read_server_websocket_frame(&mut stream1).await.unwrap());

  // Preempt stream1 by connecting stream2, then immediately stream a command on stream1 so
  // `handle_incoming_messages` can observe `!handle_command_if_active` before `wait_until_stale`
  // wins `select!`, verifying both exit paths flush CloseFrame(4000).
  let mut stream2 = connect_websocket(address, app_state.auth()).await;
  let pan = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":1,"command":{"type":"1","pan":{"dx":4.0,"dy":0.0}}}"#,
  );
  drop(stream1.write_all(&pan).await);
  drop(read_server_websocket_frame(&mut stream2).await.unwrap());

  let (close_opcode, close_payload) = tokio::time::timeout(Duration::from_secs(3), async {
    loop {
      let frame = read_server_websocket_frame(&mut stream1)
        .await
        .expect("superseded WebSocket must receive explicit close frame before EOF");
      if frame.0 == 8 {
        return frame;
      }
    }
  })
  .await
  .unwrap();
  assert_eq!(close_opcode, 8);
  assert!(close_payload.len() >= 2);
  assert_eq!(u16::from_be_bytes([close_payload[0], close_payload[1]]), WEBSOCKET_CLOSE_SUPERSEDED);
  assert_eq!(std::str::from_utf8(&close_payload[2..]).unwrap(), WEBSOCKET_CLOSE_SUPERSEDED_REASON);

  server_task.abort();
}

#[tokio::test]
async fn websocket_rejects_oversized_frame_and_fragmented_message() {
  let (address, app_state, server_task) = spawn_test_server(2).await;

  let mut stream_frame = connect_websocket(address, app_state.auth()).await;
  drop(read_server_websocket_frame(&mut stream_frame).await.unwrap());
  let oversized_frame =
    encode_masked_client_frame(true, 1, &vec![b'a'; MAX_WEBSOCKET_FRAME_SIZE + 1]);
  drop(stream_frame.write_all(&oversized_frame).await);
  let closed_frame = tokio::time::timeout(Duration::from_secs(3), async {
    matches!(read_server_websocket_frame(&mut stream_frame).await, None | Some((8, _)))
  })
  .await
  .unwrap();
  assert!(closed_frame, "expected server to close connection on oversized frame");

  // Two fragmented frames each <= MAX_WEBSOCKET_FRAME_SIZE whose combined payload exceeds
  // MAX_WEBSOCKET_MESSAGE_SIZE.
  let mut stream_message = connect_websocket(address, app_state.auth()).await;
  drop(read_server_websocket_frame(&mut stream_message).await.unwrap());
  let half = MAX_WEBSOCKET_MESSAGE_SIZE / 2 + 1;
  let frag1 = encode_masked_client_frame(false, 1, &vec![b'a'; half]);
  let frag2 = encode_masked_client_frame(true, 0, &vec![b'b'; half]);
  stream_message.write_all(&frag1).await.unwrap();
  drop(stream_message.write_all(&frag2).await);
  let closed_message = tokio::time::timeout(Duration::from_secs(3), async {
    matches!(read_server_websocket_frame(&mut stream_message).await, None | Some((8, _)))
  })
  .await
  .unwrap();
  assert!(closed_message, "expected server to close connection on oversized fragmented message");

  server_task.abort();
}

#[tokio::test]
async fn http_launch_and_websocket_upgrade_auth_end_to_end() {
  let (address, app_state, server_task) = spawn_test_server_with_auth(2, |port| {
    let auth = ServerAuth::new_for_test(port);
    #[cfg(debug_assertions)]
    let auth = auth.with_dev_token("dev-proxy-secret".to_owned());
    auth
  })
  .await;

  let (_, root_unauthorized) =
    send_http_request(address, &format!("GET / HTTP/1.1\r\nHost: {address}\r\n\r\n")).await;
  assert!(root_unauthorized.starts_with("HTTP/1.1 403"));

  let launch_path = mint_launch_path(address, app_state.auth());
  let (_, launch_response) =
    send_http_request(address, &format!("GET {launch_path} HTTP/1.1\r\nHost: {address}\r\n\r\n"))
      .await;
  assert!(launch_response.starts_with("HTTP/1.1 303"));
  assert!(launch_response.contains("location: /"));
  let set_cookie_line = launch_response
    .lines()
    .find_map(|line| line.strip_prefix("set-cookie: "))
    .expect("missing set-cookie header on /launch");
  assert!(
    set_cookie_line.ends_with("; HttpOnly; SameSite=Strict; Path=/"),
    "unexpected set-cookie flags: {set_cookie_line}"
  );
  let cookie = set_cookie_line.split(';').next().unwrap().to_owned();

  let (_, replay_response) =
    send_http_request(address, &format!("GET {launch_path} HTTP/1.1\r\nHost: {address}\r\n\r\n"))
      .await;
  assert!(replay_response.starts_with("HTTP/1.1 403"));

  let (_, root_auth) = send_http_request(
    address,
    &format!("GET / HTTP/1.1\r\nHost: {address}\r\nCookie: {cookie}\r\n\r\n"),
  )
  .await;
  #[cfg(feature = "embed-assets")]
  assert!(root_auth.starts_with("HTTP/1.1 200"));
  #[cfg(not(feature = "embed-assets"))]
  assert!(root_auth.starts_with("HTTP/1.1 404"));

  for bad_websocket in [
    format!(
      "GET /ws/stream_fractal HTTP/1.1\r\nHost: {address}\r\nCookie: {cookie}\r\n\
       Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {TEST_WEBSOCKET_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    ),
    format!(
      "GET /ws/stream_fractal HTTP/1.1\r\nHost: {address}\r\nOrigin: http://evil.example\r\nCookie: {cookie}\r\n\
       Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {TEST_WEBSOCKET_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    ),
    format!(
      "GET /ws/stream_fractal HTTP/1.1\r\nHost: evil.example:{}\r\nOrigin: http://{address}\r\nCookie: {cookie}\r\n\
       Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {TEST_WEBSOCKET_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n",
      address.port()
    ),
    format!(
      "GET /ws/stream_fractal HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\n\
       Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {TEST_WEBSOCKET_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    ),
  ] {
    let (_, response) = send_http_request(address, &bad_websocket).await;
    assert!(
      response.starts_with("HTTP/1.1 403"),
      "expected 403 for invalid WS upgrade, got: {response}"
    );
  }

  #[cfg(debug_assertions)]
  {
    let dev_websocket = format!(
      "GET /ws/stream_fractal HTTP/1.1\r\nHost: {address}\r\nOrigin: http://127.0.0.1:5173\r\n\
       x-fractal-dev-token: dev-proxy-secret\r\n\
       Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {TEST_WEBSOCKET_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    let (_, response) = send_http_request(address, &dev_websocket).await;
    assert!(
      response.starts_with("HTTP/1.1 101"),
      "expected 101 for valid dev proxy WS, got: {response}"
    );
  }

  server_task.abort();
}

#[tokio::test]
async fn http_responses_include_strict_security_headers() {
  let (address, app_state, server_task) = spawn_test_server(2).await;
  let cookie = mint_session_cookie(address, app_state.auth());
  let launch_path = mint_launch_path(address, app_state.auth());

  let assert_strict_headers = |headers: &str| {
    assert!(
      headers.contains(
        "content-security-policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self'\r\n"
      ),
      "missing strict CSP header in: {headers}"
    );
    assert!(
      headers.contains("cross-origin-opener-policy: same-origin\r\n"),
      "missing COOP header in: {headers}"
    );
    assert!(
      headers.contains("cross-origin-embedder-policy: require-corp\r\n"),
      "missing COEP header in: {headers}"
    );
    assert!(
      headers.contains("cross-origin-resource-policy: same-origin\r\n"),
      "missing CORP header in: {headers}"
    );
    assert!(
      headers.contains("x-content-type-options: nosniff\r\n"),
      "missing nosniff header in: {headers}"
    );
    assert!(
      headers.contains("referrer-policy: no-referrer\r\n"),
      "missing referrer-policy header in: {headers}"
    );
  };

  let (_, unauthorized_headers) =
    send_http_request(address, &format!("GET / HTTP/1.1\r\nHost: {address}\r\n\r\n")).await;
  assert!(unauthorized_headers.starts_with("HTTP/1.1 403"));
  assert_strict_headers(&unauthorized_headers);

  let (_, launch_headers) =
    send_http_request(address, &format!("GET {launch_path} HTTP/1.1\r\nHost: {address}\r\n\r\n"))
      .await;
  assert!(launch_headers.starts_with("HTTP/1.1 303"));
  assert_strict_headers(&launch_headers);

  let (_, root_headers) = send_http_request(
    address,
    &format!("GET / HTTP/1.1\r\nHost: {address}\r\nCookie: {cookie}\r\n\r\n"),
  )
  .await;
  assert_strict_headers(&root_headers);

  let (_, missing_headers) = send_http_request(
    address,
    &format!("GET /missing.js HTTP/1.1\r\nHost: {address}\r\nCookie: {cookie}\r\n\r\n"),
  )
  .await;
  assert!(missing_headers.starts_with("HTTP/1.1 404"));
  assert_strict_headers(&missing_headers);

  server_task.abort();
}

#[tokio::test]
async fn health_endpoint_authenticates_and_mints_usable_launch_url() {
  let (address, app_state, server_task) = spawn_test_server(2).await;
  let health_token = app_state.auth().health_token().to_owned();

  let (_, unauthorized) =
    send_http_request(address, &format!("GET /api/health HTTP/1.1\r\nHost: {address}\r\n\r\n"))
      .await;
  assert!(unauthorized.starts_with("HTTP/1.1 403"));

  let (_, with_origin) = send_http_request(
    address,
    &format!(
      "GET /api/health HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nx-fractal-health-token: {health_token}\r\n\r\n"
    ),
  )
  .await;
  assert!(with_origin.starts_with("HTTP/1.1 403"));

  let (mut stream, ok_headers) = send_http_request(
    address,
    &format!(
      "GET /api/health HTTP/1.1\r\nHost: {address}\r\nx-fractal-health-token: {health_token}\r\nConnection: close\r\n\r\n"
    ),
  )
  .await;
  assert!(ok_headers.starts_with("HTTP/1.1 200"));
  assert!(ok_headers.contains("cache-control: no-store\r\n"));
  let mut body = Vec::new();
  stream.read_to_end(&mut body).await.unwrap();
  let health: HealthResponse = serde_json::from_slice(&body).unwrap();

  let launch_path =
    health.launch_url.strip_prefix(&format!("http://{address}")).unwrap().to_owned();
  let (_, launch_response) =
    send_http_request(address, &format!("GET {launch_path} HTTP/1.1\r\nHost: {address}\r\n\r\n"))
      .await;
  assert!(launch_response.starts_with("HTTP/1.1 303"));
  let (_, replay_response) =
    send_http_request(address, &format!("GET {launch_path} HTTP/1.1\r\nHost: {address}\r\n\r\n"))
      .await;
  assert!(replay_response.starts_with("HTTP/1.1 403"));

  server_task.abort();
}

#[tokio::test]
async fn health_endpoint_returns_service_unavailable_once_idle_shutdown_commits() {
  let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
  let address = listener.local_addr().unwrap();
  let app_state = Arc::new(AppState::new(
    NonZeroU32::new(2).unwrap(),
    ServerAuth::new_for_test(address.port()),
    true,
  ));
  let health_token = app_state.auth().health_token().to_owned();
  let router = build_router(Arc::clone(&app_state));
  let server_task = tokio::spawn(async move {
    drop(axum::serve(listener, router).await);
  });

  app_state.force_idle_shutdown_for_test();

  let (_, response) = send_http_request(
    address,
    &format!(
      "GET /api/health HTTP/1.1\r\nHost: {address}\r\nx-fractal-health-token: {health_token}\r\nConnection: close\r\n\r\n"
    ),
  )
  .await;
  assert!(
    response.starts_with("HTTP/1.1 503"),
    "expected 503 during idle shutdown, got: {response}"
  );
  assert!(response.contains("cache-control: no-store\r\n"));

  let cookie = mint_session_cookie(address, app_state.auth());
  let (_, static_response) = send_http_request(
    address,
    &format!("GET / HTTP/1.1\r\nHost: {address}\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n"),
  )
  .await;
  assert!(
    static_response.starts_with("HTTP/1.1 503"),
    "expected 503 on static load during idle shutdown, got: {static_response}"
  );

  let (_, websocket_response) = send_http_request(
    address,
    &format!(
      "GET /ws/stream_fractal HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nCookie: {cookie}\r\n\
       Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {TEST_WEBSOCKET_KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    ),
  )
  .await;
  assert!(
    websocket_response.starts_with("HTTP/1.1 503"),
    "expected 503 on WS upgrade during idle shutdown, got: {websocket_response}"
  );

  server_task.abort();
}

#[test]
fn in_flight_frames_and_modular_seq_order_enforce_preemption_bounds() {
  let mut in_flight = InFlightFrames::new();
  assert_eq!(in_flight.len(), 0);
  assert_eq!(in_flight.last_render_id(), None);

  in_flight.push(1, 7);
  assert_eq!(in_flight.len(), 1);
  assert_eq!(in_flight.last_render_id(), Some(7));

  in_flight.push(2, 9);
  assert_eq!(in_flight.len(), 2);
  assert_eq!(in_flight.last_render_id(), Some(9));

  in_flight.reap(1);
  assert_eq!(in_flight.len(), 1);
  assert_eq!(in_flight.last_render_id(), Some(9));

  in_flight.reap(2);
  assert_eq!(in_flight.len(), 0);
  assert_eq!(in_flight.last_render_id(), None);

  assert!(!is_seq_after(0, 5));
  assert!(!is_seq_after(5, 5));
  assert!(is_seq_after(1, 0));
  assert!(is_seq_after(u32::MAX / 2, 1));
  assert!(!is_seq_after(1 + (u32::MAX / 2), 1));
  assert!(is_seq_after(1, u32::MAX));
}

#[test]
fn websocket_buffer_constants_match_documented_limits() {
  assert_eq!(MAX_WEBSOCKET_FRAME_SIZE, 262_144);
  assert_eq!(MAX_WEBSOCKET_MESSAGE_SIZE, 262_144);
  assert_eq!(WEBSOCKET_WRITE_BUFFER_SIZE, 131_072);
  assert_eq!(MAX_WEBSOCKET_WRITE_BUFFER_SIZE, 142_606_336);
}

#[tokio::test]
async fn websocket_keeps_wake_latch_armed_for_mid_pass_streaming() {
  let (address, app_state, server_task) = spawn_test_server(1).await;
  let mut stream = connect_websocket(address, app_state.auth()).await;
  drop(read_server_websocket_frame(&mut stream).await.unwrap());

  // Golden-Mean Siegel Disk Julia set zoomed strictly inside its irrational-rotation disk around
  // fixed point `lambda / 2` has zero cardioid shortcut, zero fast escapes, and zero short cycles
  // for `CycleDetector`: every pixel runs the full iteration budget in both debug and `--release`,
  // guaranteeing `send_frames` enters `FramePoll::Pending` and relies on `FrameWakeLatch` staying
  // armed across multiple partial flushes before completion.
  let julia = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":1,"command":{"type":"3","fractal":{"fractal":"0","cx":-0.39054087021840006,"cy":-0.5867879073469687}}}"#,
  );
  let settings = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":2,"command":{"type":"4","maxIterations":100000,"strategy":"0","passMask":64}}"#,
  );
  let resize = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":3,"command":{"type":"0","width":128,"height":128}}"#,
  );
  let zoom_interior = encode_masked_client_frame(
    true,
    1,
    br#"{"seq":4,"command":{"type":"2","centerX":-0.3687,"centerY":-0.3377,"span":0.1,"rotation":0.0}}"#,
  );
  stream.write_all(&julia).await.unwrap();
  stream.write_all(&settings).await.unwrap();
  stream.write_all(&resize).await.unwrap();
  stream.write_all(&zoom_interior).await.unwrap();

  let mut partial_frames = 0_u32;
  while partial_frames < 2 {
    let (opcode, frame) =
      tokio::time::timeout(Duration::from_millis(750), read_server_websocket_frame(&mut stream))
        .await
        .expect("mid-pass partial frame must arrive via armed FrameWakeLatch before completion")
        .unwrap();
    assert_eq!(opcode, 2);
    let frame_seq = u32::from_le_bytes(frame[0..4].try_into().unwrap());
    let ack_seq = u32::from_le_bytes(frame[8..12].try_into().unwrap());
    let completed_passes = u32::from_le_bytes(frame[16..20].try_into().unwrap());
    let tile_count = u32::from_le_bytes(frame[44..48].try_into().unwrap());
    if ack_seq == 4 {
      assert_eq!(completed_passes, 0, "expected partial frame before render completion");
      assert!(tile_count > 0, "partial frame must carry dirty tiles");
      partial_frames += 1;
    }
    let ack =
      encode_masked_client_frame(true, 2, &fractal_state::frame_codec::encode_frame_ack(frame_seq));
    stream.write_all(&ack).await.unwrap();
  }

  drop(stream);
  server_task.abort();
}
