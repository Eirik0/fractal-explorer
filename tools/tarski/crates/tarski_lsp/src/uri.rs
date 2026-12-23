//! Cross-platform RFC 8089 `file://` URI <-> filesystem path and repo-relative POSIX path codecs.

use std::path::{Component, Path, PathBuf};

use tarski_core::diagnostics::RepoPath;

const UPPER_HEX: &[u8; 16] = b"0123456789ABCDEF";

/// Canonicalize a local workspace root and normalize Windows verbatim prefixes and drive-letter
/// case (skipping blocking SMB `canonicalize` probes on UNC network shares).
#[must_use]
pub fn normalize_workspace_root(path: &Path) -> PathBuf {
  let pre_stripped = strip_verbatim_and_normalize_drive(path);
  let is_unc =
    pre_stripped.to_str().is_some_and(|raw| raw.starts_with(r"\\") && !raw.starts_with(r"\\?\"));
  if is_unc {
    return pre_stripped;
  }
  let resolved = pre_stripped.canonicalize().unwrap_or(pre_stripped);
  strip_verbatim_and_normalize_drive(&resolved)
}

/// Map a `file://` URI onto a normalized repository-relative POSIX path inside `repo_root`,
/// returning `None` for URIs outside `repo_root`.
#[must_use]
pub fn uri_to_repo_relative_path(repo_root: &Path, uri: &str) -> Option<RepoPath> {
  let document_path = file_uri_to_path(uri)?;
  strip_root_to_relative(repo_root, &document_path).or_else(|| {
    let canonical_root = repo_root.canonicalize().ok()?;
    let canonical_document =
      canonicalize_with_virtual_tail(&document_path).unwrap_or(document_path);
    strip_root_to_relative(&canonical_root, &canonical_document)
  })
}

/// Convert a `file://` URI (ignoring any `#fragment` or `?query`) into a local `PathBuf`.
#[must_use]
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
  if uri.len() < 7 || !uri[..7].eq_ignore_ascii_case("file://") {
    return None;
  }
  let without_scheme = &uri[7..];
  let end_index = without_scheme.find(['?', '#']).unwrap_or(without_scheme.len());
  let authority_and_path = &without_scheme[..end_index];

  let (authority, raw_path) = if authority_and_path.starts_with('/') {
    ("", authority_and_path)
  } else {
    let slash_offset = authority_and_path.find('/')?;
    (&authority_and_path[..slash_offset], &authority_and_path[slash_offset..])
  };

  let is_local_authority = authority.is_empty() || authority.eq_ignore_ascii_case("localhost");
  let decoded_path = percent_decode_utf8(raw_path)?;

  if !is_local_authority {
    if cfg!(windows) {
      let unc = format!(r"\\{authority}{}", decoded_path.replace('/', r"\"));
      return Some(PathBuf::from(unc));
    }
    return None;
  }

  if is_slash_windows_drive_path(&decoded_path) {
    let win_body = &decoded_path[1..];
    if cfg!(windows) {
      return Some(PathBuf::from(win_body.replace('/', r"\")));
    }
    return Some(PathBuf::from(win_body));
  }

  Some(PathBuf::from(decoded_path))
}

/// Convert an absolute filesystem `path` and 1-based line number into a `file:///...#L<line>` URI
/// suitable for LSP `DocumentLink.target`.
#[must_use]
pub fn path_to_file_uri_with_line(path: &Path, line_1: usize) -> Option<String> {
  let mut base = path_to_file_uri(path)?;
  let clamped = line_1.max(1);
  base.push_str("#L");
  base.push_str(&clamped.to_string());
  Some(base)
}

/// Convert an absolute filesystem `path` into an RFC 8089 `file://` URI.
#[must_use]
pub fn path_to_file_uri(path: &Path) -> Option<String> {
  let raw = path.to_str()?;
  let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
  let normalized = stripped.replace('\\', "/");

  if is_bare_windows_drive_path(&normalized) {
    let mut drive = normalized.as_bytes()[0];
    drive.make_ascii_uppercase();
    let rest = &normalized[2..];
    let mut out = format!("file:///{}:", char::from(drive));
    append_encoded_segments(&mut out, rest);
    return Some(out);
  }

  if normalized.starts_with('/') {
    let mut out = "file:///".to_owned();
    append_encoded_segments(&mut out, normalized.trim_start_matches('/'));
    return Some(out);
  }

  None
}

fn strip_verbatim_and_normalize_drive(path: &Path) -> PathBuf {
  let Some(raw) = path.to_str() else {
    return path.to_path_buf();
  };
  if let Some(unc_tail) = raw.strip_prefix(r"\\?\UNC\") {
    return PathBuf::from(format!(r"\\{unc_tail}"));
  }
  let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
  let bytes = stripped.as_bytes();
  if bytes.len() >= 2
    && bytes[0].is_ascii_alphabetic()
    && bytes[1] == b':'
    && (bytes.len() == 2 || matches!(bytes[2], b'\\' | b'/'))
  {
    let mut upper_drive = bytes[0];
    upper_drive.make_ascii_uppercase();
    let mut normalized = String::with_capacity(stripped.len());
    normalized.push(char::from(upper_drive));
    normalized.push_str(&stripped[1..]);
    return PathBuf::from(normalized);
  }
  PathBuf::from(stripped)
}

fn strip_root_to_relative(root: &Path, target: &Path) -> Option<RepoPath> {
  let root_parts = lexical_normalized_parts(root)?;
  let target_parts = lexical_normalized_parts(target)?;
  if target_parts.len() <= root_parts.len() {
    return None;
  }
  for (i, root_segment) in root_parts.iter().enumerate() {
    let target_segment = &target_parts[i];
    let matches = if cfg!(windows) || (i == 0 && is_drive_token(root_segment)) {
      root_segment.eq_ignore_ascii_case(target_segment)
    } else {
      root_segment == target_segment
    };
    if !matches {
      return None;
    }
  }
  let relative = target_parts[root_parts.len()..].join("/");
  RepoPath::try_new(&relative).ok()
}

fn lexical_normalized_parts(path: &Path) -> Option<Vec<String>> {
  let raw = path.to_str()?;
  let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
  let slash = stripped.replace('\\', "/");

  let mut out: Vec<String> = Vec::new();
  if is_bare_windows_drive_path(&slash) {
    out.push(slash[..2].to_ascii_uppercase());
    for segment in slash[2..].split('/') {
      push_lexical_segment(&mut out, 1, segment)?;
    }
    return Some(out);
  }

  let clean_path = Path::new(stripped);
  let mut root_floor = 0usize;
  for comp in clean_path.components() {
    match comp {
      Component::Prefix(prefix) => {
        out.push(prefix.as_os_str().to_str()?.to_ascii_uppercase());
        root_floor = out.len();
      }
      Component::RootDir => {
        if out.is_empty() {
          out.push("/".to_owned());
          root_floor = 1;
        }
      }
      Component::CurDir => {}
      Component::ParentDir => {
        if out.len() <= root_floor {
          return None;
        }
        out.pop();
      }
      Component::Normal(segment) => out.push(segment.to_str()?.to_owned()),
    }
  }
  (!out.is_empty()).then_some(out)
}

fn push_lexical_segment(out: &mut Vec<String>, floor: usize, segment: &str) -> Option<()> {
  if segment.is_empty() || segment == "." {
    return Some(());
  }
  if segment == ".." {
    if out.len() <= floor {
      return None;
    }
    out.pop();
    return Some(());
  }
  out.push(segment.to_owned());
  Some(())
}

fn canonicalize_with_virtual_tail(path: &Path) -> Option<PathBuf> {
  if let Ok(exact) = path.canonicalize() {
    return Some(exact);
  }
  let mut tail = Vec::new();
  let mut cursor = path;
  while let Some(name) = cursor.file_name() {
    tail.push(name.to_os_string());
    cursor = cursor.parent()?;
    if let Ok(mut base) = cursor.canonicalize() {
      for segment in tail.into_iter().rev() {
        base.push(segment);
      }
      return Some(base);
    }
  }
  None
}

fn append_encoded_segments(out: &mut String, slash_path: &str) {
  for (index, segment) in slash_path.split('/').enumerate() {
    if (index > 0 || slash_path.starts_with('/')) && !out.ends_with('/') {
      out.push('/');
    }
    if segment.is_empty() {
      continue;
    }
    for &byte in segment.as_bytes() {
      if is_unreserved_uri_byte(byte) {
        out.push(char::from(byte));
      } else {
        out.push('%');
        out.push(char::from(UPPER_HEX[usize::from(byte >> 4)]));
        out.push(char::from(UPPER_HEX[usize::from(byte & 0x0F)]));
      }
    }
  }
}

const fn is_unreserved_uri_byte(byte: u8) -> bool {
  byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn percent_decode_utf8(input: &str) -> Option<String> {
  let bytes = input.as_bytes();
  let mut out = Vec::with_capacity(bytes.len());
  let mut index = 0usize;
  while index < bytes.len() {
    if bytes[index] == b'%' {
      let high_nibble = decode_hex_nibble(*bytes.get(index + 1)?)?;
      let low_nibble = decode_hex_nibble(*bytes.get(index + 2)?)?;
      let decoded = (high_nibble << 4) | low_nibble;
      if decoded == 0 {
        return None;
      }
      out.push(decoded);
      index += 3;
    } else {
      out.push(bytes[index]);
      index += 1;
    }
  }
  String::from_utf8(out).ok()
}

const fn decode_hex_nibble(byte: u8) -> Option<u8> {
  match byte {
    b'0'..=b'9' => Some(byte - b'0'),
    b'a'..=b'f' => Some(byte - b'a' + 10),
    b'A'..=b'F' => Some(byte - b'A' + 10),
    _ => None,
  }
}

const fn is_slash_windows_drive_path(path: &str) -> bool {
  let b = path.as_bytes();
  b.len() >= 3
    && b[0] == b'/'
    && b[1].is_ascii_alphabetic()
    && b[2] == b':'
    && (b.len() == 3 || b[3] == b'/')
}

const fn is_bare_windows_drive_path(path: &str) -> bool {
  let b = path.as_bytes();
  b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'/')
}

const fn is_drive_token(segment: &str) -> bool {
  let b = segment.as_bytes();
  b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

#[cfg(test)]
#[path = "uri_test.rs"]
mod tests;
