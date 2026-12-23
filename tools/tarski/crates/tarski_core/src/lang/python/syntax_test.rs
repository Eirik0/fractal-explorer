use super::parse_python_315;

#[test]
fn parses_python_315_type_aliases_and_unparenthesized_multi_except_without_errors() {
  let source = "\
type JsonScalar = str | int | float | bool | None

def probe(raw: str) -> int:
  try:
    return int(raw)
  except ValueError, TypeError:
    return 0
";
  let parsed = parse_python_315(source);
  assert!(
    parsed.has_no_syntax_errors(),
    "{:?} {:?}",
    parsed.errors(),
    parsed.unsupported_syntax_errors()
  );
}
