//! Line-indexed trivia attachment, newline detection, blank-line insertion, and slot-permutation
//! `TextEdit` helpers shared across deterministic `tarski_core` auto-fix rules.

use crate::diagnostics::{ByteSpan, RepoPath, TextEdit};

pub(crate) struct SourceLineContext<'a> {
  pub(crate) path: &'a RepoPath,
  pub(crate) source: &'a str,
  pub(crate) lines: &'a LineIndex,
}

pub(crate) struct PendingViolation {
  pub(crate) line: usize,
  pub(crate) span: Option<ByteSpan>,
  pub(crate) message: String,
}

pub(crate) struct LineIndex {
  starts: Vec<usize>,
  source_len: usize,
}

impl LineIndex {
  #[must_use]
  pub(crate) fn new(source: &str) -> Self {
    let mut starts = vec![0usize];
    for (i, byte) in source.bytes().enumerate() {
      if byte == b'\n' {
        starts.push(i + 1);
      }
    }
    Self { starts, source_len: source.len() }
  }

  #[must_use]
  pub(crate) const fn line_count(&self) -> usize {
    self.starts.len()
  }

  #[must_use]
  pub(crate) fn line_at_offset(&self, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(self.source_len);
    self.starts.partition_point(|&start| start <= clamped).max(1)
  }

  #[must_use]
  pub(crate) fn has_blank_line_between(
    &self,
    source: &str,
    previous_end_line: usize,
    current_start_line: usize,
  ) -> bool {
    if current_start_line <= previous_end_line + 1 || previous_end_line >= self.starts.len() {
      return false;
    }
    let end_line = (current_start_line - 1).min(self.starts.len());
    ((previous_end_line + 1)..=end_line).any(|line_1| self.is_blank_line(source, line_1))
  }

  #[must_use]
  pub(crate) fn is_blank_line(&self, source: &str, line_1: usize) -> bool {
    self.line_text(source, line_1).trim().is_empty()
  }

  #[must_use]
  pub(crate) fn line_indent<'a>(&self, source: &'a str, line_1: usize) -> &'a str {
    let line = self.line_text(source, line_1);
    let len = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
    &line[..len]
  }

  #[must_use]
  pub(crate) fn line_text<'a>(&self, source: &'a str, line_1: usize) -> &'a str {
    let start = self.line_start(line_1);
    let end = self.line_content_end(source, line_1).max(start);
    &source[start..end]
  }

  #[must_use]
  pub(crate) fn line_start(&self, line_1: usize) -> usize {
    if line_1 == 0 {
      return 0;
    }
    self.starts.get(line_1 - 1).copied().unwrap_or(self.source_len)
  }

  #[must_use]
  pub(crate) fn line_content_end(&self, source: &str, line_1: usize) -> usize {
    if line_1 == 0 || line_1 > self.starts.len() {
      return self.source_len;
    }
    let start = self.starts[line_1 - 1];
    let raw_end = self.starts.get(line_1).map_or(self.source_len, |&next| next.saturating_sub(1));
    let bytes = source.as_bytes();
    if raw_end > start && bytes.get(raw_end - 1) == Some(&b'\r') { raw_end - 1 } else { raw_end }
  }
}

#[must_use]
pub(crate) fn blank_line_insertion_edit(
  context: &SourceLineContext<'_>,
  previous_end: usize,
  current_start: usize,
  comment_spans: &[ByteSpan],
) -> TextEdit {
  let source = context.source;
  let lines = context.lines;
  let newline = detect_newline(source);
  let previous_last =
    if previous_end > 0 { source.floor_char_boundary(previous_end - 1) } else { 0 };
  let previous_end_line = lines.line_at_offset(previous_last);
  let current_start_line = lines.line_at_offset(current_start);

  if current_start_line <= previous_end_line {
    let indent = lines.line_indent(source, current_start_line);
    let mut gap_start = current_start;
    while gap_start > previous_end && matches!(source.as_bytes()[gap_start - 1], b' ' | b'\t') {
      gap_start -= 1;
    }
    return TextEdit::new(
      context.path,
      gap_start,
      current_start,
      format!("{newline}{newline}{indent}"),
    );
  }

  let mut insert_line = previous_end_line + 1;
  for c_span in comment_spans {
    if c_span.start() >= previous_end && lines.line_at_offset(c_span.start()) == previous_end_line {
      let c_last = if c_span.end() > c_span.start() { c_span.end() - 1 } else { c_span.start() };
      let c_end_line = lines.line_at_offset(c_last);
      if c_end_line < current_start_line {
        insert_line = insert_line.max(c_end_line + 1);
      }
    }
  }

  let insert_offset = lines.line_start(insert_line);
  TextEdit::new(context.path, insert_offset, insert_offset, newline)
}

#[must_use]
pub(crate) fn detect_newline(source: &str) -> &'static str {
  let bytes = source.as_bytes();
  if let Some(offset) = bytes.iter().position(|&b| b == b'\n')
    && offset > 0
    && bytes[offset - 1] == b'\r'
  {
    return "\r\n";
  }
  "\n"
}

#[must_use]
pub(crate) fn claim_attached_comment_start_line<F>(
  lines: &LineIndex,
  source: &str,
  item_start_line: usize,
  floor_line: usize,
  is_comment_line: F,
) -> usize
where
  F: Fn(&str) -> bool,
{
  let mut start = item_start_line;
  while start > floor_line && start > 1 {
    let candidate = start - 1;
    if lines.is_blank_line(source, candidate) {
      break;
    }
    if !is_comment_line(lines.line_text(source, candidate)) {
      break;
    }
    start = candidate;
  }
  start
}

#[must_use]
pub(crate) fn gap_has_unattached_comment<F>(
  lines: &LineIndex,
  source: &str,
  gap_start_line: usize,
  gap_end_line_inclusive: usize,
  is_comment_line: F,
) -> bool
where
  F: Fn(&str) -> bool,
{
  if gap_start_line > gap_end_line_inclusive {
    return false;
  }
  for line_no in gap_start_line..=gap_end_line_inclusive {
    let text = lines.line_text(source, line_no);
    if !text.trim().is_empty() && is_comment_line(text) {
      return true;
    }
  }
  false
}

#[must_use]
pub(crate) fn permutation_crosses_barrier(
  sorted_original_indices: &[usize],
  barrier_after_slot: usize,
) -> bool {
  if barrier_after_slot + 1 >= sorted_original_indices.len() {
    return false;
  }
  sorted_original_indices[..=barrier_after_slot]
    .iter()
    .any(|&original| original > barrier_after_slot)
}

#[must_use]
pub(crate) fn claim_spanned_comment_start_line(
  lines: &LineIndex,
  source: &str,
  comment_spans: &[ByteSpan],
  item_start_line: usize,
  floor_line: usize,
) -> usize {
  let mut current = item_start_line;
  while current > floor_line && current > 1 {
    let candidate = current - 1;
    if lines.is_blank_line(source, candidate) {
      break;
    }
    let matched = comment_spans.iter().find(|span| {
      let end_last = span.end().saturating_sub(1).max(span.start());
      lines.line_at_offset(end_last) == candidate
    });
    let Some(comment) = matched else {
      break;
    };
    let c_start_line = lines.line_at_offset(comment.start());
    let ls = lines.line_start(c_start_line);
    let le = lines.line_content_end(source, candidate);
    if c_start_line < floor_line
      || !source[ls..comment.start()].bytes().all(|b| b == b' ' || b == b'\t')
      || !source[comment.end().min(le)..le].trim().is_empty()
    {
      break;
    }
    current = c_start_line;
  }
  current
}

#[must_use]
pub(crate) fn permute_comma_normalized_slots(
  context: &SourceLineContext<'_>,
  slots: &[ByteSpan],
  parts: &[(String, bool, String)],
  order: &[usize],
) -> Vec<TextEdit> {
  let last_had_comma = parts.last().is_some_and(|p| p.1);
  let last_index = order.len() - 1;
  let sorted_texts: Vec<String> = order
    .iter()
    .enumerate()
    .map(|(slot_index, &original)| {
      let (prefix, _, suffix) = &parts[original];
      if slot_index < last_index || last_had_comma {
        format!("{prefix},{suffix}")
      } else {
        format!("{prefix}{suffix}")
      }
    })
    .collect();
  permute_slots(context.path, context.source, slots, &sorted_texts)
}

#[must_use]
pub(crate) fn permute_slots(
  path: &RepoPath,
  source: &str,
  slots: &[ByteSpan],
  sorted_texts: &[String],
) -> Vec<TextEdit> {
  assert_eq!(slots.len(), sorted_texts.len(), "slot count must match sorted unit count");
  let mut edits = Vec::new();
  for (slot, replacement) in slots.iter().zip(sorted_texts) {
    if &source[slot.start()..slot.end()] != replacement {
      edits.push(TextEdit::new(path, slot.start(), slot.end(), replacement.clone()));
    }
  }
  edits
}

#[cfg(test)]
#[path = "text_fix_test.rs"]
mod tests;
