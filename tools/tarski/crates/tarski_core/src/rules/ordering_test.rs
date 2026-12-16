use super::{BandEntry, check_monotonic_bands};
use crate::diagnostics::{ByteSpan, Diagnostic};

#[test]
fn check_monotonic_bands_preserves_earliest_high_tier_and_propagates_spans() {
  let entries = [
    BandEntry { name: "make", tier: 0u8, line: 2, span: Some(ByteSpan::new(10, 14)) },
    BandEntry { name: "helperA", tier: 2u8, line: 5, span: Some(ByteSpan::new(20, 27)) },
    BandEntry { name: "helperB", tier: 2u8, line: 8, span: Some(ByteSpan::new(30, 37)) },
    BandEntry { name: "run", tier: 1u8, line: 12, span: Some(ByteSpan::new(40, 43)) },
  ];
  let mut diags = Vec::new();
  check_monotonic_bands(
    &entries,
    |entry, prev| {
      let msg = format!("{} after {} (line {})", entry.name, prev.name, prev.line);
      let diag = Diagnostic::error("src/app.ts", entry.line, "band", msg);
      match entry.span {
        Some(span) => diag.with_span(span),
        None => diag,
      }
    },
    &mut diags,
  );

  assert_eq!(diags.len(), 1);
  assert_eq!(diags[0].line, 12);
  assert_eq!(diags[0].span, Some(ByteSpan::new(40, 43)));
  assert!(diags[0].message.contains("run after helperA (line 5)"), "{}", diags[0].message);
}
