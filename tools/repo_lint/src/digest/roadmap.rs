//! Active Markdown roadmap phase and unchecked-task horizon extractor.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser as MdParser, Tag, TagEnd};

const MAX_ROADMAP_PHASE_LINES: usize = 18;
const MIN_ROADMAP_PHASES: usize = 2;

pub(super) fn extract_active_roadmap_sections(
  markdown: &str,
  target_level: u8,
  heading_prefix: &str,
) -> Vec<String> {
  let ranges = find_heading_section_ranges(markdown, target_level, heading_prefix);
  let mut blocks = Vec::new();
  for (start, end) in ranges {
    let section = markdown[start..end].trim();
    if !section_has_unchecked_task(section) {
      continue;
    }
    let filtered = filter_active_phase_lines(section);
    let mut capped: Vec<String> = filtered.iter().take(MAX_ROADMAP_PHASE_LINES).cloned().collect();
    if filtered.len() > MAX_ROADMAP_PHASE_LINES {
      capped.push(format!(
        "  - ... (+{} more active lines in section)",
        filtered.len() - MAX_ROADMAP_PHASE_LINES
      ));
    }
    let closed = close_unbalanced_inline_markdown(&capped.join("\n"));
    if !closed.is_empty() {
      blocks.push(closed);
    }
    if blocks.len() >= MIN_ROADMAP_PHASES {
      break;
    }
  }
  blocks
}

fn find_heading_section_ranges(
  markdown: &str,
  target_level: u8,
  heading_prefix: &str,
) -> Vec<(usize, usize)> {
  let mut starts: Vec<(usize, bool)> = Vec::new();
  let mut cur_start: Option<(usize, u8)> = None;
  let mut cur_text = String::new();

  for (event, range) in MdParser::new_ext(markdown, Options::ENABLE_TASKLISTS).into_offset_iter() {
    match event {
      Event::Start(Tag::Heading { level, .. }) if heading_level_num(level) <= target_level => {
        cur_start = Some((range.start, heading_level_num(level)));
        cur_text.clear();
      }
      Event::End(TagEnd::Heading(level)) if heading_level_num(level) <= target_level => {
        if let Some((s, lvl)) = cur_start.take() {
          starts.push((s, lvl == target_level && cur_text.trim().starts_with(heading_prefix)));
        }
      }
      Event::Text(t) | Event::Code(t) if cur_start.is_some() => cur_text.push_str(&t),
      _ => {}
    }
  }

  let mut out = Vec::new();
  for (idx, &(start, matches_prefix)) in starts.iter().enumerate() {
    if matches_prefix {
      let end = starts.get(idx + 1).map_or(markdown.len(), |(next_s, _)| *next_s);
      out.push((start, end));
    }
  }
  out
}

const fn heading_level_num(level: HeadingLevel) -> u8 {
  match level {
    HeadingLevel::H1 => 1,
    HeadingLevel::H2 => 2,
    HeadingLevel::H3 => 3,
    HeadingLevel::H4 => 4,
    HeadingLevel::H5 => 5,
    HeadingLevel::H6 => 6,
  }
}

fn filter_active_phase_lines(section: &str) -> Vec<String> {
  let mut subsections: Vec<Vec<&str>> = Vec::new();
  let mut current: Vec<&str> = Vec::new();
  for line in section.lines() {
    if line.starts_with("### ") && !current.is_empty() {
      subsections.push(current);
      current = vec![line];
    } else {
      current.push(line);
    }
  }
  if !current.is_empty() {
    subsections.push(current);
  }

  let mut kept = Vec::new();
  for (sub_idx, sub) in subsections.iter().enumerate() {
    let sub_text = sub.join("\n");
    if sub_idx > 0 && !section_has_unchecked_task(&sub_text) {
      continue;
    }
    let mut skip_indent: Option<usize> = None;
    for &raw_line in sub {
      let stripped = raw_line.trim_start();
      if stripped.is_empty() {
        continue;
      }
      let indent = raw_line.len() - stripped.len();
      if stripped.starts_with("- [x] ") || stripped.starts_with("- [X] ") {
        skip_indent = Some(skip_indent.map_or(indent, |prev| prev.min(indent)));
        continue;
      }
      if let Some(limit) = skip_indent
        && indent > limit
        && !stripped.starts_with("- [ ] ")
        && !stripped.starts_with("## ")
        && !stripped.starts_with("### ")
      {
        continue;
      }
      skip_indent = None;
      kept.push(raw_line.to_owned());
    }
  }
  kept
}

fn section_has_unchecked_task(section: &str) -> bool {
  MdParser::new_ext(section, Options::ENABLE_TASKLISTS)
    .any(|ev| matches!(ev, Event::TaskListMarker(false)))
}

fn close_unbalanced_inline_markdown(text: &str) -> String {
  let mut out = text.to_owned();
  if out.matches('`').count() % 2 == 1 {
    out.push('`');
  }
  if out.matches("**").count() % 2 == 1 {
    out.push_str("**");
  }
  out
}
