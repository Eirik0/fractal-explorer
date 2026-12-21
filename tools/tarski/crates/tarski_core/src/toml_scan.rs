//! Quote- and `#`-comment-aware TOML lexical section, table-array, scalar-string,
//! string-array byte-span scanners, and Cargo dependency table extractors.

use std::collections::BTreeMap;

use crate::diagnostics::ByteSpan;
use crate::rules::text_fix::{LineIndex, claim_attached_comment_start_line};

pub(crate) type CargoDepTable<'a> = (String, &'a toml::map::Map<String, toml::Value>);

pub(crate) struct ScannedSectionKey {
  pub(crate) key: String,
  pub(crate) key_span: ByteSpan,
  pub(crate) start_line: usize,
  pub(crate) end_line: usize,
}

pub(crate) struct ScannedArrayBlock {
  pub(crate) header_line: usize,
  pub(crate) header_span: ByteSpan,
  pub(crate) body_end_line: usize,
}

pub(crate) struct ScannedArrayTables {
  pub(crate) all_header_lines: Vec<usize>,
  pub(crate) by_name: BTreeMap<String, Vec<ScannedArrayBlock>>,
}

pub(crate) type DetailedSectionMap = BTreeMap<String, (usize, Vec<ScannedSectionKey>)>;

pub(crate) fn collect_cargo_dep_tables(
  parsed: &toml::Value,
  include_dev: bool,
) -> Vec<CargoDepTable<'_>> {
  let sections: &[&str] = if include_dev {
    &["dependencies", "dev-dependencies", "build-dependencies"]
  } else {
    &["dependencies", "build-dependencies"]
  };
  let mut out = Vec::new();
  for &sec in sections {
    if let Some(table) = parsed.get(sec).and_then(toml::Value::as_table) {
      out.push((sec.to_owned(), table));
    }
  }
  if let Some(targets) = parsed.get("target").and_then(toml::Value::as_table) {
    for (triple, target_val) in targets {
      for &sec in sections {
        if let Some(table) = target_val.get(sec).and_then(toml::Value::as_table) {
          out.push((format!("target.{triple}.{sec}"), table));
        }
      }
    }
  }
  out
}

pub(crate) fn scan_toml_sections_detailed(raw: &str, lines: &LineIndex) -> DetailedSectionMap {
  let mut map = DetailedSectionMap::new();
  let mut current_section: Option<String> = None;
  let mut nesting_depth = 0usize;

  for line_no in 1..=lines.line_count() {
    let raw_line = lines.line_text(raw, line_no);
    let stripped_raw = strip_toml_line_comment(raw_line);
    let stripped = stripped_raw.trim();
    if stripped.is_empty() {
      continue;
    }
    if nesting_depth > 0 {
      nesting_depth = update_toml_nesting(nesting_depth, stripped);
      if let Some(sec) = &current_section
        && let Some((_, vec)) = map.get_mut(sec)
        && let Some(last) = vec.last_mut()
      {
        last.end_line = line_no;
      }
      continue;
    }
    if stripped.starts_with("[[") {
      current_section = None;
      continue;
    }
    if stripped.starts_with('[') && stripped.ends_with(']') && stripped.len() > 2 {
      let inner = &stripped[1..stripped.len() - 1];
      let sec_name = split_toml_dotted_header(inner).join(".");
      map.entry(sec_name.clone()).or_insert_with(|| (line_no, Vec::new()));
      current_section = Some(sec_name);
      continue;
    }
    if let Some((raw_key, rhs)) = split_toml_key_value(stripped_raw) {
      let key_trim = raw_key.trim();
      let lead = raw_key.len() - raw_key.trim_start().len();
      let key_start = lines.line_start(line_no) + lead;
      let key_span = ByteSpan::new(key_start, key_start + key_trim.len());
      if let Some(sec) = &current_section
        && let Some((_, entries)) = map.get_mut(sec)
      {
        entries.push(ScannedSectionKey {
          key: unquote_toml_key(key_trim).to_owned(),
          key_span,
          start_line: line_no,
          end_line: line_no,
        });
      }
      nesting_depth = update_toml_nesting(0, rhs);
    }
  }
  map
}

pub(crate) fn scan_toml_table_array_blocks(raw: &str, lines: &LineIndex) -> ScannedArrayTables {
  let headers = collect_top_level_toml_headers(raw, lines);
  let all_header_lines: Vec<usize> = headers.iter().map(|h| h.header_line).collect();
  let mut by_name: BTreeMap<String, Vec<ScannedArrayBlock>> = BTreeMap::new();

  for (idx, hdr) in headers.iter().enumerate() {
    if !hdr.is_array {
      continue;
    }
    let next_bound = headers.get(idx + 1).map_or_else(
      || lines.line_count() + 1,
      |next| {
        claim_attached_comment_start_line(
          lines,
          raw,
          next.header_line,
          hdr.header_line + 1,
          is_toml_comment_line,
        )
      },
    );

    let mut body_end_line = hdr.header_line;
    let mut seen_blank_after_kv = false;
    for line_no in (hdr.header_line + 1)..next_bound {
      if lines.is_blank_line(raw, line_no) {
        seen_blank_after_kv = true;
      } else if !is_toml_comment_line(lines.line_text(raw, line_no)) {
        body_end_line = line_no;
        seen_blank_after_kv = false;
      } else if !seen_blank_after_kv {
        body_end_line = line_no;
      }
    }

    by_name.entry(hdr.name.clone()).or_default().push(ScannedArrayBlock {
      header_line: hdr.header_line,
      header_span: hdr.header_span,
      body_end_line,
    });
  }
  ScannedArrayTables { all_header_lines, by_name }
}

pub(crate) fn is_toml_comment_line(line: &str) -> bool {
  line.trim().starts_with('#')
}

pub(crate) fn scan_toml_single_section_ranges(
  raw: &str,
  lines: &LineIndex,
) -> BTreeMap<String, (usize, usize)> {
  let headers = collect_top_level_toml_headers(raw, lines);
  let mut ranges = BTreeMap::new();
  for (idx, hdr) in headers.iter().enumerate() {
    if !hdr.is_array {
      let end_line = headers
        .get(idx + 1)
        .map_or_else(|| lines.line_count(), |next| next.header_line.saturating_sub(1));
      ranges.insert(hdr.name.clone(), (hdr.header_line, end_line));
    }
  }
  ranges
}

pub(crate) fn find_toml_key_string_span(
  raw: &str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
) -> Option<ByteSpan> {
  let (rhs_offset, rhs) = find_toml_key_rhs(raw, lines, line_range, target_key)?;
  let rhs_trim = rhs.trim();
  if rhs_trim.len() >= 2
    && ((rhs_trim.starts_with('"') && rhs_trim.ends_with('"'))
      || (rhs_trim.starts_with('\'') && rhs_trim.ends_with('\'')))
  {
    let lead = rhs.len() - rhs.trim_start().len();
    let start = rhs_offset + lead;
    return Some(ByteSpan::new(start, start + rhs_trim.len()));
  }
  None
}

pub(crate) fn find_toml_key_array_span(
  raw: &str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
) -> Option<ByteSpan> {
  let (rhs_offset, rhs) = find_toml_key_rhs(raw, lines, line_range, target_key)?;
  let rel_open = find_first_unquoted_bracket(rhs)?;
  let open_idx = rhs_offset + rel_open;
  let close_idx = find_matching_close_bracket(raw, open_idx)?;
  Some(ByteSpan::new(open_idx, close_idx + 1))
}

pub(crate) fn scan_toml_array_string_tokens(raw: &str, array_span: ByteSpan) -> Vec<ByteSpan> {
  let bytes = raw.as_bytes();
  let mut idx = (array_span.start() + 1).min(bytes.len());
  let limit = array_span.end().saturating_sub(1).min(bytes.len());
  let mut tokens = Vec::new();

  while idx < limit {
    let b = bytes[idx];
    if b.is_ascii_whitespace() || b == b',' {
      idx += 1;
    } else if b == b'#' {
      while idx < limit && bytes[idx] != b'\n' {
        idx += 1;
      }
    } else if b == b'"' || b == b'\'' {
      let start = idx;
      if idx + 2 < limit && bytes[idx + 1] == b && bytes[idx + 2] == b {
        return Vec::new();
      }
      idx += 1;
      while idx < limit {
        if b == b'"' && bytes[idx] == b'\\' {
          idx = (idx + 2).min(limit);
        } else if bytes[idx] == b {
          idx += 1;
          break;
        } else {
          idx += 1;
        }
      }
      tokens.push(ByteSpan::new(start, idx));
    } else {
      return Vec::new();
    }
  }
  tokens
}

struct RawTomlHeader {
  name: String,
  is_array: bool,
  header_line: usize,
  header_span: ByteSpan,
}

fn find_toml_key_rhs<'a>(
  raw: &'a str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
) -> Option<(usize, &'a str)> {
  let (start_line, end_line) = line_range;
  let mut depth = 0usize;
  for line_no in start_line..=end_line.min(lines.line_count()) {
    let line_start = lines.line_start(line_no);
    let line_text = lines.line_text(raw, line_no);
    let stripped = strip_toml_line_comment(line_text);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
      continue;
    }
    if depth > 0 {
      depth = update_toml_nesting(depth, trimmed);
      continue;
    }
    if let Some((raw_key, rhs)) = split_toml_key_value(stripped) {
      if unquote_toml_key(raw_key.trim()) == target_key {
        return Some((line_start + raw_key.len() + 1, rhs));
      }
      depth = update_nesting_after_rhs(rhs);
    }
  }
  None
}

fn collect_top_level_toml_headers(raw: &str, lines: &LineIndex) -> Vec<RawTomlHeader> {
  let mut headers = Vec::new();
  let mut depth = 0usize;

  for line_no in 1..=lines.line_count() {
    let raw_line = lines.line_text(raw, line_no);
    let no_comment = strip_toml_line_comment(raw_line);
    let stripped = no_comment.trim();
    if stripped.is_empty() {
      continue;
    }
    if depth > 0 {
      depth = update_toml_nesting(depth, stripped);
      continue;
    }
    let lead = no_comment.len() - no_comment.trim_start().len();
    let span_start = lines.line_start(line_no) + lead;
    if stripped.starts_with("[[") && stripped.ends_with("]]") && stripped.len() > 4 {
      let inner = &stripped[2..stripped.len() - 2];
      let name = split_toml_dotted_header(inner).join(".");
      headers.push(RawTomlHeader {
        name,
        is_array: true,
        header_line: line_no,
        header_span: ByteSpan::new(span_start, span_start + stripped.len()),
      });
    } else if stripped.starts_with('[') && stripped.ends_with(']') && stripped.len() > 2 {
      let inner = &stripped[1..stripped.len() - 1];
      let name = split_toml_dotted_header(inner).join(".");
      headers.push(RawTomlHeader {
        name,
        is_array: false,
        header_line: line_no,
        header_span: ByteSpan::new(span_start, span_start + stripped.len()),
      });
    } else if let Some((_, rhs)) = split_toml_key_value(stripped) {
      depth = update_nesting_after_rhs(rhs);
    }
  }
  headers
}

fn split_toml_dotted_header(inner: &str) -> Vec<&str> {
  let bytes = inner.as_bytes();
  let mut parts = Vec::new();
  let mut start = 0usize;
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  for (idx, &b) in bytes.iter().enumerate() {
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if b == b'.' {
      parts.push(unquote_toml_key(inner[start..idx].trim()));
      start = idx + 1;
    }
  }
  parts.push(unquote_toml_key(inner[start..].trim()));
  parts
}

const fn update_nesting_after_rhs(rhs: &str) -> usize {
  update_toml_nesting(0, rhs)
}

fn strip_toml_line_comment(line: &str) -> &str {
  let bytes = line.as_bytes();
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  for (idx, &b) in bytes.iter().enumerate() {
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if b == b'#' {
      return &line[..idx];
    }
  }
  line
}

fn split_toml_key_value(line: &str) -> Option<(&str, &str)> {
  let bytes = line.as_bytes();
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  for (idx, &b) in bytes.iter().enumerate() {
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if b == b'=' {
      return Some((&line[..idx], &line[idx + 1..]));
    }
  }
  None
}

const fn update_toml_nesting(mut depth: usize, fragment: &str) -> usize {
  let bytes = fragment.as_bytes();
  let mut idx = 0;
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  while idx < bytes.len() {
    let b = bytes[idx];
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        idx += 1;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if matches!(b, b'[' | b'{') {
      depth += 1;
    } else if matches!(b, b']' | b'}') {
      depth = depth.saturating_sub(1);
    }
    idx += 1;
  }
  depth
}

fn unquote_toml_key(raw: &str) -> &str {
  if raw.len() >= 2
    && ((raw.starts_with('"') && raw.ends_with('"'))
      || (raw.starts_with('\'') && raw.ends_with('\'')))
  {
    &raw[1..raw.len() - 1]
  } else {
    raw
  }
}

const fn find_first_unquoted_bracket(fragment: &str) -> Option<usize> {
  let bytes = fragment.as_bytes();
  let mut idx = 0;
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;
  while idx < bytes.len() {
    let b = bytes[idx];
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        idx += 1;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if b == b'[' {
      return Some(idx);
    }
    idx += 1;
  }
  None
}

const fn find_matching_close_bracket(raw: &str, open_idx: usize) -> Option<usize> {
  let bytes = raw.as_bytes();
  let mut idx = open_idx;
  let mut depth = 0usize;
  let mut in_quote: Option<u8> = None;
  let mut escaped = false;

  while idx < bytes.len() {
    let b = bytes[idx];
    if let Some(q) = in_quote {
      if q == b'"' && b == b'\\' && !escaped {
        escaped = true;
        idx += 1;
        continue;
      }
      if b == q && !escaped {
        in_quote = None;
      }
      escaped = false;
    } else if b == b'#' {
      while idx < bytes.len() && bytes[idx] != b'\n' {
        idx += 1;
      }
      continue;
    } else if matches!(b, b'"' | b'\'') {
      in_quote = Some(b);
    } else if b == b'[' {
      depth += 1;
    } else if b == b']' {
      depth = depth.saturating_sub(1);
      if depth == 0 {
        return Some(idx);
      }
    }
    idx += 1;
  }
  None
}

#[cfg(test)]
#[path = "toml_scan_test.rs"]
mod tests;
