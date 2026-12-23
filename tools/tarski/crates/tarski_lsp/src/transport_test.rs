use std::io::Cursor;

use serde_json::json;

use super::{MAX_LSP_BODY_BYTES, TransportError, read_rpc_message, write_rpc_message};

#[test]
fn round_trips_crlf_and_lf_frames_with_multi_byte_utf8_and_clean_eof() {
  let mut wire = Vec::new();
  let first = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "note": "🚀é" });
  write_rpc_message(&mut wire, &first).unwrap();

  let second_body = r#"{"jsonrpc":"2.0","method":"initialized"}"#;
  wire.extend_from_slice(
    format!(
      "content-type: application/vscode-jsonrpc; charset=utf-8\ncontent-length: {}\n\n{second_body}",
      second_body.len()
    )
    .as_bytes(),
  );

  let mut cursor = Cursor::new(wire);
  assert_eq!(read_rpc_message(&mut cursor).unwrap(), Some(first));
  assert_eq!(
    read_rpc_message(&mut cursor).unwrap(),
    Some(json!({ "jsonrpc": "2.0", "method": "initialized" }))
  );
  assert_eq!(read_rpc_message(&mut cursor).unwrap(), None);
}

#[test]
fn rejects_oversized_missing_conflicting_and_truncated_frames() {
  let oversized = format!("Content-Length: {}\r\n\r\n{{}}", MAX_LSP_BODY_BYTES + 1);
  let error = read_rpc_message(&mut Cursor::new(oversized.into_bytes())).unwrap_err();
  assert!(matches!(error, TransportError::BodyTooLarge { .. }), "{error}");

  let missing = b"Content-Type: application/json\r\n\r\n{}".to_vec();
  let missing_error = read_rpc_message(&mut Cursor::new(missing)).unwrap_err();
  assert!(matches!(missing_error, TransportError::MissingContentLength), "{missing_error}");

  let conflicting = b"Content-Length: 2\r\nContent-Length: 4\r\n\r\n{}".to_vec();
  let conflicting_error = read_rpc_message(&mut Cursor::new(conflicting)).unwrap_err();
  assert!(matches!(conflicting_error, TransportError::InvalidHeader { .. }), "{conflicting_error}");

  let truncated = b"Content-Length: 10\r\n\r\n{}".to_vec();
  let truncated_error = read_rpc_message(&mut Cursor::new(truncated)).unwrap_err();
  assert!(matches!(truncated_error, TransportError::Io { .. }), "{truncated_error}");
}
