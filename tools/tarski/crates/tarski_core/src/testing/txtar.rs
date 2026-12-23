//! Crate-internal `.txtar` archive parser for `tarski_core` unit tests.

use std::collections::BTreeMap;

use crate::diagnostics::normalize_relative_path;

#[must_use]
pub(crate) fn parse_txtar(archive: &str) -> BTreeMap<String, String> {
  let mut files = BTreeMap::new();
  let mut current_name: Option<String> = None;
  let mut current_lines: Vec<&str> = Vec::new();
  for line in archive.lines() {
    if let Some(name) = parse_txtar_header(line) {
      if let Some(previous_name) = current_name.take() {
        files.insert(previous_name, format_txtar_body(&current_lines));
        current_lines.clear();
      }
      current_name = Some(normalize_relative_path(name));
    } else if current_name.is_some() {
      current_lines.push(line);
    }
  }
  if let Some(last_name) = current_name {
    files.insert(last_name, format_txtar_body(&current_lines));
  }
  files
}

fn parse_txtar_header(line: &str) -> Option<&str> {
  let inner = line.strip_prefix("-- ")?.strip_suffix(" --")?.trim();
  (!inner.is_empty()).then_some(inner)
}

fn format_txtar_body(lines: &[&str]) -> String {
  if lines.is_empty() {
    return String::new();
  }
  let mut joined = lines.join("\n");
  joined.push('\n');
  joined
}

#[cfg(test)]
#[path = "txtar_test.rs"]
mod tests;
