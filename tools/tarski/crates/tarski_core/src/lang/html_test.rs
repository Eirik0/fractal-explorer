use super::check_html_hygiene;
use crate::diagnostics::RepoPath;

#[test]
fn check_html_hygiene_emits_byte_spans_for_tab_target_and_attr_order() {
  let src = "\
<!doctype html>
<html lang=\"en\">
  <head><title>App</title></head>
  <body>
    <main>
      <button type=\"button\" class=\"tab-btn\" data-tab-target=\"#nope\">Tab</button>
    </main>
  </body>
</html>
";
  let mut diags = Vec::new();
  check_html_hygiene(&RepoPath::new("ui/index.html"), src, &mut diags);
  assert!(diags.iter().any(|d| d.rule == "html-attr-sorted" && d.span.is_some()), "{diags:?}");
  assert!(
    diags.iter().any(|d| d.rule == "html-tab-target-parity" && d.span.is_some()),
    "{diags:?}"
  );
}
