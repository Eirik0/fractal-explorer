use super::super::parser::parse_stylesheet;
use super::{analyze_stylesheet, check_var_parity};
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};

fn lint_css(source: &str) -> Vec<Diagnostic> {
  let path = RepoPath::new("src/app.css");
  let sheet = parse_stylesheet(source);
  let mut diagnostics = Vec::new();
  let usage = analyze_stylesheet(&path, source, &sheet, &mut diagnostics);
  check_var_parity(&path, source, &usage.references, &usage.defined, &mut diagnostics);
  diagnostics
}

#[test]
fn valid_modern_css_passes_with_zero_diagnostics() {
  let source = "\
:root {
  color-scheme: dark;
  --fg: #fff;
  --bg: rgb(30 30 30 / 80%);
  --gap: 0px;
}

.panel {
  position: relative;
  display: flex;
  gap: calc(var(--gap) + 4px);
  padding: 0;
  margin: 0;
  color: var(--fg);
  background: var(--bg);
  transition: opacity 0s ease;
}

@media (prefers-reduced-motion: reduce) {
  .panel {
    transition: none;
  }
}

.nested {
  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
}
";
  assert!(lint_css(source).is_empty(), "unexpected diagnostics: {:?}", lint_css(source));
}

#[test]
fn flags_important_with_exact_byte_span() {
  let source = ".btn { color: red !important; }\n";
  let diagnostics = lint_css(source);
  assert_eq!(diagnostics.len(), 1);
  assert_eq!(diagnostics[0].rule, "css-no-important");
  let span = diagnostics[0].span.unwrap();
  assert_eq!(&source[span.start()..span.end()], "!important");
}

#[test]
fn flags_duplicate_property_and_duplicate_selector_in_same_scope() {
  let source = "\
.card {
  color: white;
  color: black;
}
.card {
  display: block;
}
";
  let diagnostics = lint_css(source);
  assert!(diagnostics.iter().any(|d| d.rule == "css-duplicate-property"));
  assert!(diagnostics.iter().any(|d| d.rule == "css-duplicate-selector"));
}

#[test]
fn flags_unknown_property_and_recess_order_violation() {
  let source = "\
.box {
  color: white;
  display: flex;
  bogus-prop: 1;
}
";
  let diagnostics = lint_css(source);
  assert!(diagnostics.iter().any(|d| d.rule == "css-property-order"));
  assert!(diagnostics.iter().any(|d| d.rule == "css-unknown-property"));
}

#[test]
fn flags_legacy_colors_zero_lengths_uppercase_and_collapsible_hex() {
  let source = "\
.bad {
  margin: 0px;
  color: #FFF;
  background-color: #aabbcc;
  border-color: rgba(1, 2, 3, 0.5);
  outline-color: rgb(1, 2, 3);
}
";
  let diagnostics = lint_css(source);
  let value_diagnostics: Vec<_> =
    diagnostics.iter().filter(|d| d.rule == "css-value-hygiene").collect();
  assert_eq!(value_diagnostics.len(), 5, "got: {value_diagnostics:?}");
}

#[test]
fn flags_undefined_var_reference_including_nested_calc() {
  let source = ".x { width: calc(var(--missing-width) / 2); }\n";
  let diagnostics = lint_css(source);
  assert_eq!(diagnostics.len(), 1);
  assert_eq!(diagnostics[0].rule, "css-var-parity");
  let span = diagnostics[0].span.unwrap();
  assert_eq!(&source[span.start()..span.end()], "--missing-width");
}

#[test]
fn css_property_order_slot_permutes_around_custom_properties_comments_and_missing_semicolons() {
  let source = "\
.card {
  /* Foreground token */
  color: white; /* fg note */
  /* Local gap token */
  --local-gap: 8px;
  /* Reduced-motion override */
  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
  gap: var(--local-gap);
  display: flex
}
";
  let diagnostics = lint_css(source);
  assert!(
    diagnostics.iter().all(|d| d.rule == "css-property-order" && !d.edits.is_empty()),
    "{diagnostics:?}"
  );
  let edits = select_non_overlapping_edits(source, &RepoPath::new("src/app.css"), &diagnostics);
  let fixed = apply_text_edits(source, &edits).unwrap();
  let expected = "\
.card {
  display: flex;
  /* Local gap token */
  --local-gap: 8px;
  /* Reduced-motion override */
  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
  gap: var(--local-gap);
  /* Foreground token */
  color: white; /* fg note */
}
";
  assert_eq!(fixed, expected);
  assert!(lint_css(&fixed).is_empty(), "idempotency failed: {:?}", lint_css(&fixed));

  let with_banner = "\
.banner {
  color: white;

  /* Typography section */

  display: flex;
}
";
  let banner_diagnostics = lint_css(with_banner);
  assert_eq!(banner_diagnostics.len(), 1);
  assert!(banner_diagnostics[0].edits.is_empty(), "mid-block banner must stay diagnostic-only");
}
