use super::super::parser::parse_stylesheet;
use super::{analyze_stylesheet, check_var_parity};
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};

fn lint_css(src: &str) -> Vec<Diagnostic> {
  let path = RepoPath::new("src/app.css");
  let sheet = parse_stylesheet(src);
  let mut diags = Vec::new();
  let usage = analyze_stylesheet(&path, src, &sheet, &mut diags);
  check_var_parity(&path, src, &usage.references, &usage.defined, &mut diags);
  diags
}

#[test]
fn valid_modern_css_passes_with_zero_diagnostics() {
  let src = "\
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
  assert!(lint_css(src).is_empty(), "unexpected diagnostics: {:?}", lint_css(src));
}

#[test]
fn flags_important_with_exact_byte_span() {
  let src = ".btn { color: red !important; }\n";
  let diags = lint_css(src);
  assert_eq!(diags.len(), 1);
  assert_eq!(diags[0].rule, "css-no-important");
  let span = diags[0].span.unwrap();
  assert_eq!(&src[span.start()..span.end()], "!important");
}

#[test]
fn flags_duplicate_property_and_duplicate_selector_in_same_scope() {
  let src = "\
.card {
  color: white;
  color: black;
}
.card {
  display: block;
}
";
  let diags = lint_css(src);
  assert!(diags.iter().any(|d| d.rule == "css-duplicate-property"));
  assert!(diags.iter().any(|d| d.rule == "css-duplicate-selector"));
}

#[test]
fn flags_unknown_property_and_recess_order_violation() {
  let src = "\
.box {
  color: white;
  display: flex;
  bogus-prop: 1;
}
";
  let diags = lint_css(src);
  assert!(diags.iter().any(|d| d.rule == "css-property-order"));
  assert!(diags.iter().any(|d| d.rule == "css-unknown-property"));
}

#[test]
fn flags_legacy_colors_zero_lengths_uppercase_and_collapsible_hex() {
  let src = "\
.bad {
  margin: 0px;
  color: #FFF;
  background-color: #aabbcc;
  border-color: rgba(1, 2, 3, 0.5);
  outline-color: rgb(1, 2, 3);
}
";
  let diags = lint_css(src);
  let value_diags: Vec<_> = diags.iter().filter(|d| d.rule == "css-value-hygiene").collect();
  assert_eq!(value_diags.len(), 5, "got: {value_diags:?}");
}

#[test]
fn flags_undefined_var_reference_including_nested_calc() {
  let src = ".x { width: calc(var(--missing-width) / 2); }\n";
  let diags = lint_css(src);
  assert_eq!(diags.len(), 1);
  assert_eq!(diags[0].rule, "css-var-parity");
  let span = diags[0].span.unwrap();
  assert_eq!(&src[span.start()..span.end()], "--missing-width");
}

#[test]
fn css_property_order_slot_permutes_around_custom_props_comments_and_missing_semicolons() {
  let src = "\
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
  let diags = lint_css(src);
  assert!(diags.iter().all(|d| d.rule == "css-property-order" && !d.edits.is_empty()), "{diags:?}");
  let edits = select_non_overlapping_edits(src, &RepoPath::new("src/app.css"), &diags);
  let fixed = apply_text_edits(src, &edits).unwrap();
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
  let banner_diags = lint_css(with_banner);
  assert_eq!(banner_diags.len(), 1);
  assert!(banner_diags[0].edits.is_empty(), "mid-block banner must stay diagnostic-only");
}
