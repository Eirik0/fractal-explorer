use super::{QuoteStyle, is_void_element, parse_html};

#[test]
fn parses_valid_html5_document_tree_and_void_elements() {
  let src = "\
<!doctype html>
<html lang=\"en\">
  <head>
    <meta charset=\"UTF-8\" />
    <title>Demo</title>
  </head>
  <body>
    <main>
      <button class=\"btn\" type=\"button\" hidden>Go</button>
    </main>
  </body>
</html>
";
  let doc = parse_html(src);
  assert_eq!(doc.errors.len(), 0, "unexpected parse errors: {:?}", doc.errors);
  assert_eq!(doc.doctype.as_ref().unwrap().raw, "<!doctype html>");
  assert!(!doc.doctype_preceded_by_content);
  assert_eq!(doc.roots.len(), 1);
  assert_eq!(doc.roots[0].tag, "html");
  let body = &doc.roots[0].children[1];
  let main_el = &body.children[0];
  let btn = &main_el.children[0];
  assert_eq!(btn.attrs.len(), 3);
  assert_eq!(btn.attrs[0].value.as_ref().unwrap().quote, QuoteStyle::Double);
  assert!(btn.attrs[2].value.is_none());
  assert!(is_void_element("meta"));
  assert!(!is_void_element("main"));
}

#[test]
fn reports_mismatched_closing_tag_void_end_tag_and_self_closing_non_void() {
  let mismatched = parse_html("<div><span></div>");
  assert!(mismatched.errors.iter().any(|e| e.rule == "html-tag-balance"));

  let void_close = parse_html("<meta charset=\"UTF-8\"></meta>");
  assert!(void_close.errors.iter().any(|e| e.rule == "html-tag-balance"));

  let self_closed_div = parse_html("<div />");
  assert!(self_closed_div.errors.iter().any(|e| e.rule == "html-tag-balance"));
}

#[test]
fn preserves_raw_script_body_with_angle_brackets() {
  let src = "<script>const ok = a < b && c > d;</script>";
  let doc = parse_html(src);
  assert_eq!(doc.errors.len(), 0);
  assert_eq!(doc.roots[0].tag, "script");
  assert_eq!(doc.roots[0].text_content, "const ok = a < b && c > d;");
}

fn assert_element_spans_valid(source: &str, elements: &[super::HtmlElement]) {
  for el in elements {
    assert!(el.tag_span.end() <= source.len());
    assert!(source.is_char_boundary(el.tag_span.start()));
    assert!(source.is_char_boundary(el.tag_span.end()));
    for attr in &el.attrs {
      assert!(attr.span.end() <= source.len());
      assert!(source.is_char_boundary(attr.span.start()));
      assert!(source.is_char_boundary(attr.span.end()));
      assert!(source.is_char_boundary(attr.name_span.start()));
      assert!(source.is_char_boundary(attr.name_span.end()));
      if let Some(val) = &attr.value {
        assert!(val.span.end() <= source.len());
        assert!(source.is_char_boundary(val.span.start()));
        assert!(source.is_char_boundary(val.span.end()));
      }
    }
    assert_element_spans_valid(source, &el.children);
  }
}

#[test]
fn parser_is_total_on_utf8_prefixes_and_malformed_html_svg_fragments() {
  let corpus = [
    "<!doctype html><!-- ✦ --><html lang=\"en\"><head><title>π</title></head><body><main><svg viewBox=\"0 0 24 24\"><path d=\"M0 0\" /></svg></main></body></html>",
    "<div a=><span attr=\"unclosed>text</div",
    "<!-- unclosed comment",
    "<!doctype html",
    "<script>const x = 1 < 2;",
    "</> < <div />",
  ];
  for sample in corpus {
    for (idx, _) in sample.char_indices() {
      let prefix = &sample[..idx];
      let doc = parse_html(prefix);
      if let Some(dt) = &doc.doctype {
        assert!(dt.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(dt.span.start()));
        assert!(prefix.is_char_boundary(dt.span.end()));
      }
      for err in &doc.errors {
        assert!(err.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(err.span.start()));
        assert!(prefix.is_char_boundary(err.span.end()));
      }
      assert_element_spans_valid(prefix, &doc.roots);
    }
  }
}
