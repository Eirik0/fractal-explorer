//! Bounded `Content-Length` JSON-RPC 2.0 framing over `stdio` byte streams.

use std::fmt;
use std::io::{self, BufRead, Write};

use serde_json::Value;

/// Maximum accepted JSON-RPC body payload size (`16 MiB`).
pub const MAX_LSP_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_HEADER_LINES: usize = 32;
const MAX_HEADER_LINE_BYTES: usize = 4 * 1024;

/// Structured framing and serialization errors for LSP `stdio` transport.
#[derive(Debug)]
pub enum TransportError {
  BodyTooLarge { length: usize, max: usize },
  HeaderLimitExceeded { detail: String },
  InvalidHeader { detail: String },
  InvalidUtf8 { source: std::string::FromUtf8Error },
  Io { source: io::Error },
  Json { source: serde_json::Error },
  MissingContentLength,
}

impl fmt::Display for TransportError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::BodyTooLarge { length, max } => {
        write!(f, "LSP message body ({length} bytes) exceeds maximum ({max} bytes)")
      }
      Self::HeaderLimitExceeded { detail } | Self::InvalidHeader { detail } => f.write_str(detail),
      Self::InvalidUtf8 { source } => write!(f, "invalid UTF-8 in LSP message: {source}"),
      Self::Io { source } => write!(f, "LSP transport I/O error: {source}"),
      Self::Json { source } => write!(f, "LSP JSON error: {source}"),
      Self::MissingContentLength => f.write_str("missing Content-Length header in LSP frame"),
    }
  }
}

impl std::error::Error for TransportError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      Self::InvalidUtf8 { source } => Some(source),
      Self::Io { source } => Some(source),
      Self::Json { source } => Some(source),
      _ => None,
    }
  }
}

/// Read one `Content-Length`-framed JSON-RPC message from `reader`, returning `Ok(None)` on clean
/// stream EOF before a frame begins.
///
/// # Errors
///
/// Returns `TransportError` on malformed headers, oversized frames, truncated bodies, invalid
/// UTF-8, or malformed JSON payloads.
pub fn read_rpc_message(reader: &mut dyn BufRead) -> Result<Option<Value>, TransportError> {
  let mut line_buffer = Vec::with_capacity(128);
  let mut content_length: Option<usize> = None;
  let mut header_count = 0usize;

  loop {
    if header_count >= MAX_HEADER_LINES {
      return Err(TransportError::HeaderLimitExceeded {
        detail: format!("LSP frame exceeded {MAX_HEADER_LINES} header lines"),
      });
    }
    let read_len = read_bounded_header_line(reader, &mut line_buffer)?;
    if read_len == 0 {
      if header_count == 0 {
        return Ok(None);
      }
      return Err(TransportError::Io {
        source: io::Error::new(io::ErrorKind::UnexpectedEof, "EOF inside LSP header block"),
      });
    }
    header_count += 1;

    let raw_line = std::str::from_utf8(&line_buffer).map_err(|error| {
      TransportError::InvalidHeader { detail: format!("non-UTF-8 LSP header line: {error}") }
    })?;
    let trimmed = raw_line
      .strip_suffix("\r\n")
      .or_else(|| raw_line.strip_suffix('\n'))
      .ok_or_else(|| TransportError::InvalidHeader {
        detail: "unterminated LSP header line before EOF".to_owned(),
      })?;

    if trimmed.is_empty() {
      break;
    }

    let Some((name, value)) = trimmed.split_once(':') else {
      return Err(TransportError::InvalidHeader {
        detail: format!("malformed LSP header `{trimmed}`"),
      });
    };
    if name.trim().eq_ignore_ascii_case("content-length") {
      let parsed_len =
        value.trim().parse::<usize>().map_err(|_| TransportError::InvalidHeader {
          detail: format!("invalid Content-Length value `{}`", value.trim()),
        })?;
      if parsed_len > MAX_LSP_BODY_BYTES {
        return Err(TransportError::BodyTooLarge { length: parsed_len, max: MAX_LSP_BODY_BYTES });
      }
      if let Some(previous) = content_length
        && previous != parsed_len
      {
        return Err(TransportError::InvalidHeader {
          detail: format!("conflicting Content-Length headers ({previous} vs {parsed_len})"),
        });
      }
      content_length = Some(parsed_len);
    }
  }

  let Some(length) = content_length else {
    return Err(TransportError::MissingContentLength);
  };
  let mut body = vec![0u8; length];
  reader.read_exact(&mut body).map_err(|source| TransportError::Io { source })?;
  let utf8 = String::from_utf8(body).map_err(|source| TransportError::InvalidUtf8 { source })?;
  let payload = serde_json::from_str(&utf8).map_err(|source| TransportError::Json { source })?;
  Ok(Some(payload))
}

/// Write one `Content-Length`-framed JSON-RPC message to `writer` and flush the stream.
///
/// # Errors
///
/// Returns `TransportError` if JSON serialization fails, the serialized payload exceeds
/// `MAX_LSP_BODY_BYTES`, or writing to `writer` fails.
pub fn write_rpc_message(writer: &mut dyn Write, payload: &Value) -> Result<(), TransportError> {
  let body = serde_json::to_vec(payload).map_err(|source| TransportError::Json { source })?;
  if body.len() > MAX_LSP_BODY_BYTES {
    return Err(TransportError::BodyTooLarge { length: body.len(), max: MAX_LSP_BODY_BYTES });
  }
  write!(writer, "Content-Length: {}\r\n\r\n", body.len())
    .and_then(|()| writer.write_all(&body))
    .and_then(|()| writer.flush())
    .map_err(|source| TransportError::Io { source })
}

fn read_bounded_header_line(
  reader: &mut dyn BufRead,
  buffer: &mut Vec<u8>,
) -> Result<usize, TransportError> {
  buffer.clear();
  loop {
    let available = reader.fill_buf().map_err(|source| TransportError::Io { source })?;
    if available.is_empty() {
      return Ok(buffer.len());
    }
    if let Some(newline_offset) = available.iter().position(|&b| b == b'\n') {
      let take = newline_offset + 1;
      if buffer.len() + take > MAX_HEADER_LINE_BYTES {
        return Err(TransportError::HeaderLimitExceeded {
          detail: format!("LSP header line exceeds {MAX_HEADER_LINE_BYTES} bytes"),
        });
      }
      buffer.extend_from_slice(&available[..take]);
      reader.consume(take);
      return Ok(buffer.len());
    }
    let take = available.len();
    if buffer.len() + take > MAX_HEADER_LINE_BYTES {
      return Err(TransportError::HeaderLimitExceeded {
        detail: format!("LSP header line exceeds {MAX_HEADER_LINE_BYTES} bytes"),
      });
    }
    buffer.extend_from_slice(available);
    reader.consume(take);
  }
}

#[cfg(test)]
#[path = "transport_test.rs"]
mod tests;
