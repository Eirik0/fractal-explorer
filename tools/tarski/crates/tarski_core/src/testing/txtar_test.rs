use super::parse_txtar;

#[test]
fn parses_entries_normalizing_paths_ignoring_preamble_and_preserving_empty_files() {
  let archive = "\
ignored preamble comment before first header
-- crates\\demo\\src\\lib.rs --
pub fn value() -> u32 {
  --not a header--
  42
}
-- empty.txt --
-- docs/note.md --
line one
";
  let files = parse_txtar(archive);
  assert_eq!(files.len(), 3);
  assert_eq!(
    files.get("crates/demo/src/lib.rs").map(String::as_str),
    Some("pub fn value() -> u32 {\n  --not a header--\n  42\n}\n"),
  );
  assert_eq!(files.get("empty.txt").map(String::as_str), Some(""));
  assert_eq!(files.get("docs/note.md").map(String::as_str), Some("line one\n"));
}
