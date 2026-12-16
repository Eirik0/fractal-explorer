use super::super::toml_scan::find_toml_key_array_span;
use super::{build_dictionary_sort_edits, build_toml_string_array_edits};
use crate::diagnostics::apply_text_edits;
use crate::rules::text_fix::{LineIndex, SourceLineCtx};

#[test]
fn sorts_multiline_toml_string_arrays_with_attached_comments_and_bails_on_banners() {
  let src = "\
[topology]
checked_dir_roots = [
  # UI package
  \"web-ui/src\", # frontend
  \"crates\"
]
";
  let lines = LineIndex::new(src);
  let ctx = SourceLineCtx { rel: "project.toml", source: src, lines: &lines };
  let span = find_toml_key_array_span(src, &lines, (2, 7), "checked_dir_roots").unwrap();
  let edits = build_toml_string_array_edits(&ctx, span, &["web-ui/src", "crates"]);
  let fixed = apply_text_edits(src, &edits).unwrap();
  let expected = "\
[topology]
checked_dir_roots = [
  \"crates\",
  # UI package
  \"web-ui/src\" # frontend
]
";
  assert_eq!(fixed, expected);

  let with_banner = "\
[topology]
checked_dir_roots = [
  \"web-ui/src\",

  # Standalone section banner

  \"crates\",
]
";
  let b_lines = LineIndex::new(with_banner);
  let b_ctx = SourceLineCtx { rel: "project.toml", source: with_banner, lines: &b_lines };
  let b_span =
    find_toml_key_array_span(with_banner, &b_lines, (2, 9), "checked_dir_roots").unwrap();
  let b_edits = build_toml_string_array_edits(&b_ctx, b_span, &["web-ui/src", "crates"]);
  assert_eq!(b_edits, Vec::new());
}

#[test]
fn sorts_and_deduplicates_dictionaries_while_preserving_header_comments() {
  let dict = "# Tooling words\r\nzebra\r\nalpha\r\nalpha\r\n";
  let edits = build_dictionary_sort_edits("tools/dictionaries/tooling.txt", dict);
  let fixed = apply_text_edits(dict, &edits).unwrap();
  assert_eq!(fixed, "# Tooling words\r\nalpha\r\nzebra\r\n");
}
