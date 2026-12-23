use super::{BandEntry, check_monotonic_bands};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};

#[test]
fn check_monotonic_bands_preserves_earliest_high_tier_and_propagates_spans() {
  let entries = [
    BandEntry { name: "make", tier: 0u8, line: 2, span: Some(ByteSpan::new(10, 14)) },
    BandEntry { name: "helperA", tier: 2u8, line: 5, span: Some(ByteSpan::new(20, 27)) },
    BandEntry { name: "helperB", tier: 2u8, line: 8, span: Some(ByteSpan::new(30, 37)) },
    BandEntry { name: "run", tier: 1u8, line: 12, span: Some(ByteSpan::new(40, 43)) },
  ];
  let app_path = RepoPath::new("src/app.ts");
  let mut diagnostics = Vec::new();
  check_monotonic_bands(
    &entries,
    |entry, previous| {
      let message = format!("{} after {} (line {})", entry.name, previous.name, previous.line);
      let diagnostic = Diagnostic::error(&app_path, entry.line, "band", message);
      match entry.span {
        Some(span) => diagnostic.with_span(span),
        None => diagnostic,
      }
    },
    &mut diagnostics,
  );

  assert_eq!(diagnostics.len(), 1);
  assert_eq!(diagnostics[0].line, 12);
  assert_eq!(diagnostics[0].span, Some(ByteSpan::new(40, 43)));
  assert!(
    diagnostics[0].message.contains("run after helperA (line 5)"),
    "{}",
    diagnostics[0].message
  );
}
