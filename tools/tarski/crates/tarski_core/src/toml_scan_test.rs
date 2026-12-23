use super::{
  collect_cargo_dep_tables,
  find_toml_key_array_span,
  find_toml_key_inline_table_span,
  find_toml_key_string_span,
  scan_toml_array_string_tokens,
  scan_toml_inline_table_entries,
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
  let (header_line, keys) = sections.get("workspace.lints.clippy").unwrap();
  assert_eq!(*header_line, 1);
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

  let array_span = find_toml_key_array_span(raw, &lines, (9, 10), "keys").unwrap();
  let tokens = scan_toml_array_string_tokens(raw, array_span);
  assert_eq!(tokens.len(), 2);
  assert_eq!(&raw[tokens[0].start()..tokens[0].end()], "\"max_width\"");
  assert_eq!(&raw[tokens[1].start()..tokens[1].end()], "\"comment_width\"");

  let file_span = find_toml_key_string_span(raw, &lines, (9, 10), "file").unwrap();
  assert_eq!(&raw[file_span.start()..file_span.end()], "\".rustfmt.toml\"");
  let inline_comment_span = find_toml_key_string_span(raw, &lines, (2, 7), "unwrap_used").unwrap();
  assert_eq!(&raw[inline_comment_span.start()..inline_comment_span.end()], "\"warn\"");
}

#[test]
fn splits_quoted_dotted_target_headers_and_collects_cargo_dep_tables() {
  let raw = "\
[dependencies]
core-dep = \"1.0\"

[dev-dependencies]
proptest = \"1.0\"

[target.'cfg(target_arch = \"wasm32\")'.dependencies]
wasm-dep = \"0.1\"

[target.\"x86_64.custom.triple\".build-dependencies]
cc = \"1.0\"
";
  let lines = LineIndex::new(raw);
  let sections = scan_toml_sections_detailed(raw, &lines);
  let (_, wasm_keys) = sections.get("target.cfg(target_arch = \"wasm32\").dependencies").unwrap();
  assert_eq!(wasm_keys.len(), 1);
  assert_eq!(wasm_keys[0].key, "wasm-dep");
  assert_eq!(&raw[wasm_keys[0].key_span.start()..wasm_keys[0].key_span.end()], "wasm-dep");

  let (_, dotted_keys) = sections.get("target.x86_64.custom.triple.build-dependencies").unwrap();
  assert_eq!(dotted_keys[0].key, "cc");

  let parsed: toml::Value = toml::from_str(raw).unwrap();
  let prod_sections: Vec<String> =
    collect_cargo_dep_tables(&parsed, false).into_iter().map(|(section, _)| section).collect();
  assert_eq!(
    prod_sections,
    vec![
      "dependencies",
      "target.cfg(target_arch = \"wasm32\").dependencies",
      "target.x86_64.custom.triple.build-dependencies",
    ]
  );
  let all_sections: Vec<String> =
    collect_cargo_dep_tables(&parsed, true).into_iter().map(|(section, _)| section).collect();
  assert!(all_sections.contains(&"dev-dependencies".to_owned()), "{all_sections:?}");
}

#[test]
fn scans_inline_table_entries_including_nested_string_arrays() {
  let raw = "\
[[naming.scoped]]
banned_subwords = { dir = \"direction\", ws = [\"websocket\", \"whitespace\", \"workspace\"] }
paths = [\"crates/**\"]
";
  let lines = LineIndex::new(raw);
  let span = find_toml_key_inline_table_span(raw, &lines, (2, 3), "banned_subwords").unwrap();
  let entries = scan_toml_inline_table_entries(raw, span);
  assert_eq!(entries.len(), 2);
  assert_eq!(entries[0].key, "dir");
  assert_eq!(&raw[entries[0].value_span.start()..entries[0].value_span.end()], "\"direction\"");
  assert_eq!(entries[1].key, "ws");
  assert_eq!(
    &raw[entries[1].value_span.start()..entries[1].value_span.end()],
    "[\"websocket\", \"whitespace\", \"workspace\"]"
  );
}
