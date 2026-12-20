use super::{
  find_toml_key_array_span,
  find_toml_key_string_span,
  scan_toml_array_string_tokens,
  scan_toml_sections_detailed,
  scan_toml_single_section_ranges,
  scan_toml_table_array_blocks,
};
use crate::rules::text_fix::LineIndex;

#[test]
fn scans_multiline_toml_sections_table_arrays_and_quoted_string_arrays() {
  let raw = "\
[workspace.lints.clippy]
all = {
  level = \"warn\",
  priority = -1
}
unwrap_used = \"warn\" # inline '#' inside comment

[[thresholds]]
file = \".rustfmt.toml\"
keys = [\"max_width\", \"comment_width\"]
";
  let lines = LineIndex::new(raw);
  let sections = scan_toml_sections_detailed(raw, &lines);
  let (hdr_line, keys) = sections.get("workspace.lints.clippy").unwrap();
  assert_eq!(*hdr_line, 1);
  assert_eq!(keys.len(), 2);
  assert_eq!(keys[0].start_line, 2);
  assert_eq!(keys[0].end_line, 5);
  assert_eq!(keys[1].start_line, 6);

  let ranges = scan_toml_single_section_ranges(raw, &lines);
  assert_eq!(ranges.get("workspace.lints.clippy"), Some(&(1, 7)));

  let tables = scan_toml_table_array_blocks(raw, &lines);
  let thresh = tables.by_name.get("thresholds").unwrap();
  assert_eq!(thresh.len(), 1);
  assert_eq!(thresh[0].header_line, 8);
  assert_eq!(thresh[0].body_end_line, 10);

  let arr_span = find_toml_key_array_span(raw, &lines, (9, 10), "keys").unwrap();
  let tokens = scan_toml_array_string_tokens(raw, arr_span);
  assert_eq!(tokens.len(), 2);
  assert_eq!(&raw[tokens[0].start()..tokens[0].end()], "\"max_width\"");
  assert_eq!(&raw[tokens[1].start()..tokens[1].end()], "\"comment_width\"");

  let file_span = find_toml_key_string_span(raw, &lines, (9, 10), "file").unwrap();
  assert_eq!(&raw[file_span.start()..file_span.end()], "\".rustfmt.toml\"");
  let inline_comment_span = find_toml_key_string_span(raw, &lines, (2, 7), "unwrap_used").unwrap();
  assert_eq!(&raw[inline_comment_span.start()..inline_comment_span.end()], "\"warn\"");
}
