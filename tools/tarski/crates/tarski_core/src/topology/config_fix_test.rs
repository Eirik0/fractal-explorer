use std::collections::BTreeSet;

use super::{
  JsoncArrayElemSpan,
  build_dictionary_sort_edits,
  build_jsonc_string_array_edits,
  build_toml_string_array_edits,
};
use crate::diagnostics::{ByteSpan, apply_text_edits};
use crate::rules::text_fix::{LineIndex, SourceLineCtx};
use crate::toml_scan::find_toml_key_array_span;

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
fn sorts_single_line_jsonc_arrays_containing_glob_and_url_literals_while_bailing_on_ast_comments() {
  let src = "{\"ignorePaths\": [\"uv.lock\", \"target/*\", \".git\"]}\n";
  let lines = LineIndex::new(src);
  let ctx = SourceLineCtx { rel: ".cspell.json", source: src, lines: &lines };
  let array_start = src.find('[').unwrap();
  let array_end = src.find(']').unwrap() + 1;
  let array_span = ByteSpan::new(array_start, array_end);
  let elems = [("uv.lock", "\"uv.lock\""), ("target/*", "\"target/*\""), (".git", "\".git\"")].map(
    |(value, token)| {
      let start = src.find(token).unwrap();
      JsoncArrayElemSpan {
        value: value.to_owned(),
        elem_span: ByteSpan::new(start, start + token.len()),
      }
    },
  );

  let edits = build_jsonc_string_array_edits(&ctx, array_span, &elems, &[]);
  let fixed = apply_text_edits(src, &edits).unwrap();
  assert_eq!(fixed, "{\"ignorePaths\": [\".git\", \"target/*\", \"uv.lock\"]}\n");

  let intersecting_comment = [ByteSpan::new(array_start + 1, array_start + 5)];
  assert_eq!(
    build_jsonc_string_array_edits(&ctx, array_span, &elems, &intersecting_comment),
    Vec::new()
  );
}

#[test]
fn sorts_validated_dictionaries_preserving_crlf_and_lf_line_endings() {
  let dict_crlf = "zebra\r\nalpha\r\nalpha\r\n";
  let words = BTreeSet::from(["alpha", "zebra"]);
  let edits =
    build_dictionary_sort_edits("tools/dictionaries/tooling-and-ci.txt", dict_crlf, &words);
  let fixed = apply_text_edits(dict_crlf, &edits).unwrap();
  assert_eq!(fixed, "alpha\r\nzebra\r\n");

  let already_sorted = "alpha\nzebra\n";
  assert_eq!(
    build_dictionary_sort_edits("tools/dictionaries/tooling-and-ci.txt", already_sorted, &words),
    Vec::new()
  );
}
