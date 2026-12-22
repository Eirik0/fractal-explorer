use super::super::parser::parse_html;
use super::analyze_html;
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};

fn lint_html(src: &str) -> Vec<Diagnostic> {
  let doc = parse_html(src);
  let mut diags = Vec::new();
  analyze_html(&RepoPath::new("ui/index.html"), src, &doc, &mut diags);
  diags
}

#[test]
fn valid_strict_html_document_passes_with_zero_diagnostics() {
  let src = "\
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
  let diags = lint_html(src);
  assert_eq!(diags.len(), 0, "unexpected diagnostics: {diags:?}");
}

#[test]
fn flags_doctype_attr_quotes_attr_order_kebab_case_and_duplicate_id() {
  let src = "\
<!DOCTYPE html>
<html lang=\"en\">
  <head><title>Bad</title></head>
  <body>
    <main>
      <div id='Bad_Id' class=\"ok-cls BadClass\" data-z=\"1\" data-a=\"2\"></div>
      <div id=\"dup-id\"></div>
      <div id=\"dup-id\"></div>
    </main>
  </body>
</html>
";
  let diags = lint_html(src);
  assert!(diags.iter().any(|d| d.rule == "html-doctype" && d.span.is_some()));
  assert!(diags.iter().any(|d| d.rule == "html-attr-quotes" && d.span.is_some()));
  assert!(diags.iter().any(|d| d.rule == "html-attr-sorted" && d.span.is_some()));
  assert!(diags.iter().any(|d| d.rule == "html-kebab-case" && d.span.is_some()));
  assert!(diags.iter().any(|d| d.rule == "html-duplicate-id" && d.span.is_some()));
}

#[test]
fn flags_inline_script_inline_style_missing_main_a11y_sri_and_tab_target() {
  let src = "\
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
  let diags = lint_html(src);
  assert!(diags.iter().any(|d| d.rule == "html-no-inline-script"));
  assert!(diags.iter().any(|d| d.rule == "html-no-inline-style"));
  assert!(diags.iter().any(|d| d.rule == "html-require-main"));
  assert!(diags.iter().any(|d| d.rule == "html-require-sri"));
  assert!(diags.iter().any(|d| d.rule == "html-tab-target-parity"));
  let a11y_count = diags.iter().filter(|d| d.rule == "html-a11y").count();
  assert_eq!(a11y_count, 2, "expected button type + input label diagnostics: {diags:?}");
}

#[test]
fn allows_inline_svg_camelcase_attrs_and_flags_missing_html_root_or_unlabeled_select_textarea() {
  let svg_src = "\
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
  assert_eq!(lint_html(svg_src).len(), 0, "unexpected SVG diags: {:?}", lint_html(svg_src));

  let missing_html =
    "<!doctype html><main><select id=\"mode\"></select><textarea></textarea></main>";
  let diags = lint_html(missing_html);
  assert!(diags.iter().any(|d| d.rule == "html-doctype"), "{diags:?}");
  let a11y_count = diags.iter().filter(|d| d.rule == "html-a11y").count();
  assert_eq!(a11y_count, 2, "expected select + textarea label diagnostics: {diags:?}");
}

#[test]
fn html_attr_sorted_emits_idempotent_multiline_and_svg_preserving_edits_and_skips_duplicates() {
  let src = "\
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
  let diags = lint_html(src);
  assert!(diags.iter().all(|d| d.rule == "html-attr-sorted" && !d.edits.is_empty()), "{diags:?}");
  let edits = select_non_overlapping_edits(src, &RepoPath::new("ui/index.html"), &diags);
  let fixed = apply_text_edits(src, &edits).unwrap();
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

  let dup_src = "\
<!doctype html>
<html lang=\"en\">
  <head><title>Dup</title></head>
  <body><main><div id=\"a\" class=\"c\" id=\"b\"></div></main></body>
</html>
";
  let dup_diags = lint_html(dup_src);
  let sort_diag = dup_diags.iter().find(|d| d.rule == "html-attr-sorted").unwrap();
  assert!(sort_diag.edits.is_empty(), "duplicate attrs must stay diagnostic-only: {sort_diag:?}");

  let unquoted_src = "\
<!doctype html>
<html lang=\"en\">
  <head><title>Unquoted</title></head>
  <body><main><div data-x=\"1\" class=></div></main></body>
</html>
";
  let unquoted_diags = lint_html(unquoted_src);
  let unquoted_sort = unquoted_diags.iter().find(|d| d.rule == "html-attr-sorted").unwrap();
  assert!(
    unquoted_sort.edits.is_empty(),
    "unquoted/incomplete attrs must stay diagnostic-only: {unquoted_sort:?}"
  );
}
