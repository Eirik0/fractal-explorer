use super::super::parser::parse_html;
use super::analyze_html;
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};

fn lint_html(source: &str) -> Vec<Diagnostic> {
  let document = parse_html(source);
  let mut diagnostics = Vec::new();
  analyze_html(&RepoPath::new("ui/index.html"), source, &document, &mut diagnostics);
  diagnostics
}

#[test]
fn valid_strict_html_document_passes_with_zero_diagnostics() {
  let source = "\
<!doctype html>
<html lang=\"en\">
  <head>
    <meta charset=\"UTF-8\" />
    <title>Demo</title>
    <link rel=\"stylesheet\" href=\"./style.css\" />
    <script src=\"./main.ts\" type=\"module\"></script>
  </head>
  <body>
    <main>
      <button class=\"tab-btn\" type=\"button\" data-tab-target=\"#panel-one\">Tab</button>
      <div id=\"panel-one\">
        <label for=\"zoom-input\">Zoom</label>
        <input id=\"zoom-input\" type=\"number\" />
        <label><input type=\"checkbox\" />Enable</label>
        <input type=\"range\" aria-label=\"Opacity\" />
      </div>
    </main>
  </body>
</html>
";
  let diagnostics = lint_html(source);
  assert_eq!(diagnostics.len(), 0, "unexpected diagnostics: {diagnostics:?}");
}

#[test]
fn flags_doctype_attribute_quotes_attribute_order_kebab_case_and_duplicate_id() {
  let source = "\
<!DOCTYPE html>
<html lang=\"en\">
  <head><title>Bad</title></head>
  <body>
    <main>
      <div id='Bad_Id' class=\"ok-cls BadClass\" data-z=\"1\" data-a=\"2\"></div>
      <div id=\"duplicate-id\"></div>
      <div id=\"duplicate-id\"></div>
    </main>
  </body>
</html>
";
  let diagnostics = lint_html(source);
  assert!(diagnostics.iter().any(|d| d.rule == "html-doctype" && d.span.is_some()));
  assert!(diagnostics.iter().any(|d| d.rule == "html-attr-quotes" && d.span.is_some()));
  assert!(diagnostics.iter().any(|d| d.rule == "html-attr-sorted" && d.span.is_some()));
  assert!(diagnostics.iter().any(|d| d.rule == "html-kebab-case" && d.span.is_some()));
  assert!(diagnostics.iter().any(|d| d.rule == "html-duplicate-id" && d.span.is_some()));
}

#[test]
fn flags_inline_script_inline_style_missing_main_a11y_sri_and_tab_target() {
  let source = "\
<!doctype html>
<html lang=\"en\">
  <head>
    <title>Bad</title>
    <style>body { color: red; }</style>
    <script src=\"https://cdn.example.com/lib.js\" crossorigin=\"anonymous\"></script>
    <script>alert(1)</script>
  </head>
  <body>
    <main hidden></main>
    <button onclick=\"go()\" style=\"color:red\" data-tab-target=\"#missing-tab\">Go</button>
    <input type=\"text\" />
  </body>
</html>
";
  let diagnostics = lint_html(source);
  assert!(diagnostics.iter().any(|d| d.rule == "html-no-inline-script"));
  assert!(diagnostics.iter().any(|d| d.rule == "html-no-inline-style"));
  assert!(diagnostics.iter().any(|d| d.rule == "html-require-main"));
  assert!(diagnostics.iter().any(|d| d.rule == "html-require-sri"));
  assert!(diagnostics.iter().any(|d| d.rule == "html-tab-target-parity"));
  let a11y_count = diagnostics.iter().filter(|d| d.rule == "html-a11y").count();
  assert_eq!(a11y_count, 2, "expected button type + input label diagnostics: {diagnostics:?}");
}

#[test]
fn allows_svg_camelcase_attributes_and_flags_missing_html_root_or_unlabeled_controls() {
  let svg_source = "\
<!doctype html>
<html lang=\"en\">
  <head><title>Icons</title></head>
  <body>
    <main>
      <svg preserveAspectRatio=\"xMidYMid meet\" viewBox=\"0 0 24 24\"><path d=\"M0 0\" /></svg>
    </main>
  </body>
</html>
";
  assert_eq!(
    lint_html(svg_source).len(),
    0,
    "unexpected SVG diagnostics: {:?}",
    lint_html(svg_source)
  );

  let missing_html =
    "<!doctype html><main><select id=\"mode\"></select><textarea></textarea></main>";
  let diagnostics = lint_html(missing_html);
  assert!(diagnostics.iter().any(|d| d.rule == "html-doctype"), "{diagnostics:?}");
  let a11y_count = diagnostics.iter().filter(|d| d.rule == "html-a11y").count();
  assert_eq!(a11y_count, 2, "expected select + textarea label diagnostics: {diagnostics:?}");
}

#[test]
fn html_attribute_sorted_emits_idempotent_multiline_and_svg_edits_and_skips_duplicates() {
  let source = "\
<!doctype html>
<html lang=\"en\">
  <head><title>Fix</title></head>
  <body>
    <main>
      <button
        aria-label=\"Close\"
        disabled
        type=\"button\"
        id=\"close-btn\"
        class=\"primary\"
      >X</button>
      <svg viewBox=\"0 0 24 24\" preserveAspectRatio=\"none\" class=\"icon\"></svg>
    </main>
  </body>
</html>
";
  let diagnostics = lint_html(source);
  assert!(
    diagnostics.iter().all(|d| d.rule == "html-attr-sorted" && !d.edits.is_empty()),
    "{diagnostics:?}"
  );
  let edits = select_non_overlapping_edits(source, &RepoPath::new("ui/index.html"), &diagnostics);
  let fixed = apply_text_edits(source, &edits).unwrap();
  let expected = "\
<!doctype html>
<html lang=\"en\">
  <head><title>Fix</title></head>
  <body>
    <main>
      <button
        class=\"primary\"
        id=\"close-btn\"
        type=\"button\"
        aria-label=\"Close\"
        disabled
      >X</button>
      <svg class=\"icon\" preserveAspectRatio=\"none\" viewBox=\"0 0 24 24\"></svg>
    </main>
  </body>
</html>
";
  assert_eq!(fixed, expected);
  assert!(lint_html(&fixed).is_empty(), "idempotency check failed: {:?}", lint_html(&fixed));

  let duplicate_source = "\
<!doctype html>
<html lang=\"en\">
  <head><title>Duplicate</title></head>
  <body><main><div id=\"a\" class=\"c\" id=\"b\"></div></main></body>
</html>
";
  let duplicate_diagnostics = lint_html(duplicate_source);
  let sort_diagnostic =
    duplicate_diagnostics.iter().find(|d| d.rule == "html-attr-sorted").unwrap();
  assert!(
    sort_diagnostic.edits.is_empty(),
    "duplicate attributes must stay diagnostic-only: {sort_diagnostic:?}"
  );

  let unquoted_source = "\
<!doctype html>
<html lang=\"en\">
  <head><title>Unquoted</title></head>
  <body><main><div data-x=\"1\" class=></div></main></body>
</html>
";
  let unquoted_diagnostics = lint_html(unquoted_source);
  let unquoted_sort = unquoted_diagnostics.iter().find(|d| d.rule == "html-attr-sorted").unwrap();
  assert!(
    unquoted_sort.edits.is_empty(),
    "unquoted/incomplete attributes must stay diagnostic-only: {unquoted_sort:?}"
  );
}
