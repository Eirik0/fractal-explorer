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

pub(crate) struct ScannedSection {
  pub(crate) name: String,
  pub(crate) header_line: usize,
  pub(crate) keys: Vec<ScannedSectionKey>,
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

impl ScannedArrayTables {
  pub(crate) fn find_attached_sub_table<'a>(
    &self,
    sections: &'a [ScannedSection],
    entry_header_line: usize,
    sub_table_name: &str,
  ) -> Option<&'a ScannedSection> {
    let start = self.all_header_lines.partition_point(|&line| line <= entry_header_line);
    let next_header = *self.all_header_lines.get(start)?;
    sections
      .iter()
      .find(|section| section.header_line == next_header && section.name == sub_table_name)
  }
}

pub(crate) struct ScannedInlineTableEntry {
  pub(crate) key: String,
  pub(crate) key_span: ByteSpan,
  pub(crate) value_span: ByteSpan,
  pub(crate) entry_span: ByteSpan,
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
  for &section in sections {
    if let Some(table) = parsed.get(section).and_then(toml::Value::as_table) {
      out.push((section.to_owned(), table));
    }
  }
  if let Some(targets) = parsed.get("target").and_then(toml::Value::as_table) {
    for (triple, target_value) in targets {
      for &section in sections {
        if let Some(table) = target_value.get(section).and_then(toml::Value::as_table) {
          out.push((format!("target.{triple}.{section}"), table));
        }
      }
    }
  }
  out
}

pub(crate) fn scan_toml_sections_detailed(raw: &str, lines: &LineIndex) -> DetailedSectionMap {
  let mut map = DetailedSectionMap::new();
  for section in scan_toml_sections_list(raw, lines) {
    let entry = map.entry(section.name).or_insert_with(|| (section.header_line, Vec::new()));
    entry.1.extend(section.keys);
  }
  map
}

pub(crate) fn scan_toml_sections_list(raw: &str, lines: &LineIndex) -> Vec<ScannedSection> {
  let mut sections: Vec<ScannedSection> = Vec::new();
  let mut active_section: Option<usize> = None;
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
      if let Some(section_index) = active_section
        && let Some(last) = sections[section_index].keys.last_mut()
      {
        last.end_line = line_no;
      }
      continue;
    }
    if stripped.starts_with("[[") {
      active_section = None;
      continue;
    }
    if stripped.starts_with('[') && stripped.ends_with(']') && stripped.len() > 2 {
      let inner = &stripped[1..stripped.len() - 1];
      let name = split_toml_dotted_header(inner).join(".");
      sections.push(ScannedSection { name, header_line: line_no, keys: Vec::new() });
      active_section = Some(sections.len() - 1);
      continue;
    }
    if let Some((raw_key, rhs)) = split_toml_key_value(stripped_raw) {
      let key_trim = raw_key.trim();
      let lead = raw_key.len() - raw_key.trim_start().len();
      let key_start = lines.line_start(line_no) + lead;
      let key_span = ByteSpan::new(key_start, key_start + key_trim.len());
      if let Some(section_index) = active_section {
        sections[section_index].keys.push(ScannedSectionKey {
          key: unquote_toml_key(key_trim).to_owned(),
          key_span,
          start_line: line_no,
          end_line: line_no,
        });
      }
      nesting_depth = update_toml_nesting(0, rhs);
    }
  }
  sections
}

pub(crate) fn scan_toml_table_array_blocks(raw: &str, lines: &LineIndex) -> ScannedArrayTables {
  let headers = collect_top_level_toml_headers(raw, lines);
  let all_header_lines: Vec<usize> = headers.iter().map(|h| h.header_line).collect();
  let mut by_name: BTreeMap<String, Vec<ScannedArrayBlock>> = BTreeMap::new();

  for (index, header) in headers.iter().enumerate() {
    if !header.is_array {
      continue;
    }
    let next_bound = headers.get(index + 1).map_or_else(
      || lines.line_count() + 1,
      |next| {
        claim_attached_comment_start_line(
          lines,
          raw,
          next.header_line,
          header.header_line + 1,
          is_toml_comment_line,
        )
      },
    );

    let mut body_end_line = header.header_line;
    let mut seen_blank_after_key_value = false;
    for line_no in (header.header_line + 1)..next_bound {
      if lines.is_blank_line(raw, line_no) {
        seen_blank_after_key_value = true;
      } else if !is_toml_comment_line(lines.line_text(raw, line_no)) {
        body_end_line = line_no;
        seen_blank_after_key_value = false;
      } else if !seen_blank_after_key_value {
        body_end_line = line_no;
      }
    }

    by_name.entry(header.name.clone()).or_default().push(ScannedArrayBlock {
      header_line: header.header_line,
      header_span: header.header_span,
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
  for (index, header) in headers.iter().enumerate() {
    if !header.is_array {
      let end_line = headers
        .get(index + 1)
        .map_or_else(|| lines.line_count(), |next| next.header_line.saturating_sub(1));
      ranges.insert(header.name.clone(), (header.header_line, end_line));
    }
  }
  ranges
}

pub(crate) fn find_toml_key_span(
  raw: &str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
) -> Option<ByteSpan> {
  find_toml_key_entry(raw, lines, line_range, target_key).map(|(key_span, _, _)| key_span)
}

pub(crate) fn find_toml_key_string_span(
  raw: &str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
) -> Option<ByteSpan> {
  let (_, rhs_offset, rhs) = find_toml_key_entry(raw, lines, line_range, target_key)?;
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
  find_toml_key_delimited_span(raw, lines, line_range, target_key, (b'[', b']'))
}

pub(crate) fn find_toml_key_inline_table_span(
  raw: &str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
) -> Option<ByteSpan> {
  find_toml_key_delimited_span(raw, lines, line_range, target_key, (b'{', b'}'))
}

pub(crate) fn scan_toml_inline_table_entries(
  raw: &str,
  table_span: ByteSpan,
) -> Vec<ScannedInlineTableEntry> {
  let bytes = raw.as_bytes();
  let start = (table_span.start() + 1).min(bytes.len());
  let limit = table_span.end().saturating_sub(1).min(bytes.len());
  let mut entries = Vec::new();
  let mut cursor = start;
  let mut entry_start = start;
  let mut depth = 0usize;
  let mut quotes = QuoteState::new();

  while cursor <= limit {
    let at_end = cursor == limit;
    let is_comma = !at_end && quotes.is_unquoted() && depth == 0 && bytes[cursor] == b',';
    if at_end || is_comma {
      if let Some(entry) = parse_inline_table_entry(raw, entry_start, cursor) {
        entries.push(entry);
      }
      entry_start = cursor + 1;
      cursor += 1;
      continue;
    }
    let byte = bytes[cursor];
    if quotes.step(byte) {
      if matches!(byte, b'[' | b'{') {
        depth += 1;
      } else if matches!(byte, b']' | b'}') {
        depth = depth.saturating_sub(1);
      }
    }
    cursor += 1;
  }
  entries
}

pub(crate) fn scan_toml_array_string_tokens(raw: &str, array_span: ByteSpan) -> Vec<ByteSpan> {
  let bytes = raw.as_bytes();
  let mut index = (array_span.start() + 1).min(bytes.len());
  let limit = array_span.end().saturating_sub(1).min(bytes.len());
  let mut tokens = Vec::new();

  while index < limit {
    let b = bytes[index];
    if b.is_ascii_whitespace() || b == b',' {
      index += 1;
    } else if b == b'#' {
      while index < limit && bytes[index] != b'\n' {
        index += 1;
      }
    } else if b == b'"' || b == b'\'' {
      let start = index;
      if index + 2 < limit && bytes[index + 1] == b && bytes[index + 2] == b {
        return Vec::new();
      }
      index += 1;
      while index < limit {
        if b == b'"' && bytes[index] == b'\\' {
          index = (index + 2).min(limit);
        } else if bytes[index] == b {
          index += 1;
          break;
        } else {
          index += 1;
        }
      }
      tokens.push(ByteSpan::new(start, index));
    } else {
      return Vec::new();
    }
  }
  tokens
}

struct QuoteState {
  in_quote: Option<u8>,
  escaped: bool,
}

impl QuoteState {
  const fn new() -> Self {
    Self { in_quote: None, escaped: false }
  }

  /// Advance past `byte`, returning `true` when `byte` is outside quotes and not a quote opener.
  const fn step(&mut self, byte: u8) -> bool {
    if let Some(quote) = self.in_quote {
      if quote == b'"' && byte == b'\\' && !self.escaped {
        self.escaped = true;
        return false;
      }
      if byte == quote && !self.escaped {
        self.in_quote = None;
      }
      self.escaped = false;
      false
    } else if matches!(byte, b'"' | b'\'') {
      self.in_quote = Some(byte);
      false
    } else {
      true
    }
  }

  const fn is_unquoted(&self) -> bool {
    self.in_quote.is_none()
  }
}

struct RawTomlHeader {
  name: String,
  is_array: bool,
  header_line: usize,
  header_span: ByteSpan,
}

fn find_toml_key_delimited_span(
  raw: &str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
  delimiters: (u8, u8),
) -> Option<ByteSpan> {
  let (_, rhs_offset, rhs) = find_toml_key_entry(raw, lines, line_range, target_key)?;
  let relative_open = find_first_unquoted_delimiter(rhs, delimiters.0)?;
  let open_index = rhs_offset + relative_open;
  let close_index = find_matching_close_delimiter(raw, open_index, delimiters)?;
  Some(ByteSpan::new(open_index, close_index + 1))
}

fn find_toml_key_entry<'a>(
  raw: &'a str,
  lines: &LineIndex,
  line_range: (usize, usize),
  target_key: &str,
) -> Option<(ByteSpan, usize, &'a str)> {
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
      let key_trim = raw_key.trim();
      if unquote_toml_key(key_trim) == target_key {
        let lead = raw_key.len() - raw_key.trim_start().len();
        let key_start = line_start + lead;
        let key_span = ByteSpan::new(key_start, key_start + key_trim.len());
        return Some((key_span, line_start + raw_key.len() + 1, rhs));
      }
      depth = update_toml_nesting(0, rhs);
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
      depth = update_toml_nesting(0, rhs);
    }
  }
  headers
}

fn split_toml_dotted_header(inner: &str) -> Vec<&str> {
  let mut parts = Vec::new();
  let mut start = 0usize;
  let mut quotes = QuoteState::new();
  for (index, &byte) in inner.as_bytes().iter().enumerate() {
    if quotes.step(byte) && byte == b'.' {
      parts.push(unquote_toml_key(inner[start..index].trim()));
      start = index + 1;
    }
  }
  parts.push(unquote_toml_key(inner[start..].trim()));
  parts
}

fn strip_toml_line_comment(line: &str) -> &str {
  let mut quotes = QuoteState::new();
  for (index, &byte) in line.as_bytes().iter().enumerate() {
    if quotes.step(byte) && byte == b'#' {
      return &line[..index];
    }
  }
  line
}

fn parse_inline_table_entry(
  raw: &str,
  start: usize,
  end: usize,
) -> Option<ScannedInlineTableEntry> {
  let fragment = &raw[start..end];
  let lead = fragment.len() - fragment.trim_start().len();
  let trimmed = fragment.trim();
  if trimmed.is_empty() {
    return None;
  }
  let entry_start = start + lead;
  let entry_end = entry_start + trimmed.len();
  let (raw_key, raw_value) = split_toml_key_value(trimmed)?;
  let key_trim = raw_key.trim();
  let value_trim = raw_value.trim();
  let value_lead = raw_value.len() - raw_value.trim_start().len();
  let value_start = entry_start + raw_key.len() + 1 + value_lead;
  Some(ScannedInlineTableEntry {
    key: unquote_toml_key(key_trim).to_owned(),
    key_span: ByteSpan::new(entry_start, entry_start + key_trim.len()),
    value_span: ByteSpan::new(value_start, value_start + value_trim.len()),
    entry_span: ByteSpan::new(entry_start, entry_end),
  })
}

fn split_toml_key_value(line: &str) -> Option<(&str, &str)> {
  let mut quotes = QuoteState::new();
  for (index, &byte) in line.as_bytes().iter().enumerate() {
    if quotes.step(byte) && byte == b'=' {
      return Some((&line[..index], &line[index + 1..]));
    }
  }
  None
}

const fn update_toml_nesting(mut depth: usize, fragment: &str) -> usize {
  let bytes = fragment.as_bytes();
  let mut index = 0;
  let mut quotes = QuoteState::new();
  while index < bytes.len() {
    let byte = bytes[index];
    if quotes.step(byte) {
      if matches!(byte, b'[' | b'{') {
        depth += 1;
      } else if matches!(byte, b']' | b'}') {
        depth = depth.saturating_sub(1);
      }
    }
    index += 1;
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

const fn find_first_unquoted_delimiter(fragment: &str, delimiter: u8) -> Option<usize> {
  let bytes = fragment.as_bytes();
  let mut index = 0;
  let mut quotes = QuoteState::new();
  while index < bytes.len() {
    let byte = bytes[index];
    if quotes.step(byte) && byte == delimiter {
      return Some(index);
    }
    index += 1;
  }
  None
}

const fn find_matching_close_delimiter(
  raw: &str,
  open_index: usize,
  delimiters: (u8, u8),
) -> Option<usize> {
  let (open_byte, close_byte) = delimiters;
  let bytes = raw.as_bytes();
  let mut index = open_index;
  let mut depth = 0usize;
  let mut quotes = QuoteState::new();

  while index < bytes.len() {
    let byte = bytes[index];
    if quotes.is_unquoted() && byte == b'#' {
      while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
      }
      continue;
    }
    if quotes.step(byte) {
      if byte == open_byte {
        depth += 1;
      } else if byte == close_byte {
        depth = depth.saturating_sub(1);
        if depth == 0 {
          return Some(index);
        }
      }
    }
    index += 1;
  }
  None
}

#[cfg(test)]
#[path = "toml_scan_test.rs"]
mod tests;
