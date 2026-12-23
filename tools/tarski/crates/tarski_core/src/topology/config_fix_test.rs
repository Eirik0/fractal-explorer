use super::{JsoncSortableItem, build_jsonc_container_sort_edits, build_toml_string_array_edits};
use crate::diagnostics::{ByteSpan, RepoPath, apply_text_edits};
use crate::rules::text_fix::{LineIndex, SourceLineContext};
use crate::toml_scan::find_toml_key_array_span;

#[test]
fn sorts_multiline_toml_string_arrays_with_attached_comments_and_bails_on_banners() {
  let source = "\
[topology]
checked_dir_roots = [
  # UI package
  \"web-ui/src\", # frontend
  \"crates\" # backend
]
";
  let project_path = RepoPath::new("project.toml");
  let lines = LineIndex::new(source);
  let context = SourceLineContext { path: &project_path, source, lines: &lines };
  let span = find_toml_key_array_span(source, &lines, (2, 7), "checked_dir_roots").unwrap();
  let edits = build_toml_string_array_edits(&context, span, &["web-ui/src", "crates"]);
  let fixed = apply_text_edits(source, &edits).unwrap();
  let expected = "\
[topology]
checked_dir_roots = [
  \"crates\", # backend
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
  let b_context = SourceLineContext { path: &project_path, source: with_banner, lines: &b_lines };
  let b_span =
    find_toml_key_array_span(with_banner, &b_lines, (2, 9), "checked_dir_roots").unwrap();
  let b_edits = build_toml_string_array_edits(&b_context, b_span, &["web-ui/src", "crates"]);
  assert_eq!(b_edits, Vec::new());
}

#[test]
fn sorts_single_line_jsonc_arrays_containing_glob_and_url_literals_while_bailing_on_ast_comments() {
  let source = "{\"ignorePaths\": [\"uv.lock\", \"target/*\", \".git\"]}\n";
  let cspell_path = RepoPath::new(".cspell.json");
  let lines = LineIndex::new(source);
  let context = SourceLineContext { path: &cspell_path, source, lines: &lines };
  let array_start = source.find('[').unwrap();
  let array_end = source.find(']').unwrap() + 1;
  let array_span = ByteSpan::new(array_start, array_end);
  let items = [("uv.lock", "\"uv.lock\""), ("target/*", "\"target/*\""), (".git", "\".git\"")].map(
    |(value, token)| {
      let start = source.find(token).unwrap();
      JsoncSortableItem {
        sort_key: value.to_owned(),
        span: ByteSpan::new(start, start + token.len()),
      }
    },
  );

  let edits = build_jsonc_container_sort_edits(&context, array_span, &items, &[]);
  let fixed = apply_text_edits(source, &edits).unwrap();
  assert_eq!(fixed, "{\"ignorePaths\": [\".git\", \"target/*\", \"uv.lock\"]}\n");

  let intersecting_comment = [ByteSpan::new(array_start + 1, array_start + 5)];
  assert_eq!(
    build_jsonc_container_sort_edits(&context, array_span, &items, &intersecting_comment),
    Vec::new()
  );
}

#[test]
fn preserves_whitespace_before_inline_comments_on_comma_less_last_jsonc_elements() {
  let cspell_path = RepoPath::new(".cspell.json");

  let moves_earlier = "\
{
  \"dictionaries\": [
    \"zeta\",
    \"alpha\" // moves up
  ]
}
";
  let lines = LineIndex::new(moves_earlier);
  let context = SourceLineContext { path: &cspell_path, source: moves_earlier, lines: &lines };
  let span = ByteSpan::new(moves_earlier.find('[').unwrap(), moves_earlier.find(']').unwrap() + 1);
  let items = [("zeta", "\"zeta\""), ("alpha", "\"alpha\"")].map(|(key, token)| {
    let start = moves_earlier.find(token).unwrap();
    JsoncSortableItem { sort_key: key.to_owned(), span: ByteSpan::new(start, start + token.len()) }
  });
  let comment_start = moves_earlier.find("// moves up").unwrap();
  let comments = [ByteSpan::new(comment_start, comment_start + "// moves up".len())];
  let edits = build_jsonc_container_sort_edits(&context, span, &items, &comments);
  assert_eq!(
    apply_text_edits(moves_earlier, &edits).unwrap(),
    "{\n  \"dictionaries\": [\n    \"alpha\", // moves up\n    \"zeta\"\n  ]\n}\n"
  );

  let stays_last = "\
{
  \"dictionaries\": [
    \"beta\",
    \"alpha\",
    \"zeta\" // stays last
  ]
}
";
  let s_lines = LineIndex::new(stays_last);
  let s_context = SourceLineContext { path: &cspell_path, source: stays_last, lines: &s_lines };
  let s_span = ByteSpan::new(stays_last.find('[').unwrap(), stays_last.find(']').unwrap() + 1);
  let s_items =
    [("beta", "\"beta\""), ("alpha", "\"alpha\""), ("zeta", "\"zeta\"")].map(|(key, token)| {
      let start = stays_last.find(token).unwrap();
      JsoncSortableItem {
        sort_key: key.to_owned(),
        span: ByteSpan::new(start, start + token.len()),
      }
    });
  let s_comment_start = stays_last.find("// stays last").unwrap();
  let s_comments = [ByteSpan::new(s_comment_start, s_comment_start + "// stays last".len())];
  let s_edits = build_jsonc_container_sort_edits(&s_context, s_span, &s_items, &s_comments);
  assert_eq!(
    s_edits.len(),
    2,
    "unmoved comma-less last element must not emit a spurious edit: {s_edits:?}"
  );
  assert_eq!(
    apply_text_edits(stays_last, &s_edits).unwrap(),
    "{\n  \"dictionaries\": [\n    \"alpha\",\n    \"beta\",\n    \"zeta\" // stays last\n  ]\n}\n"
  );
}
