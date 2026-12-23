use super::{QuoteStyle, is_void_element, parse_html};

#[test]
fn parses_valid_html5_document_tree_and_void_elements() {
  let source = "\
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
  let document = parse_html(source);
  assert_eq!(document.errors.len(), 0, "unexpected parse errors: {:?}", document.errors);
  assert_eq!(document.doctype.as_ref().unwrap().raw, "<!doctype html>");
  assert!(!document.doctype_preceded_by_content);
  assert_eq!(document.roots.len(), 1);
  assert_eq!(document.roots[0].tag, "html");
  let body = &document.roots[0].children[1];
  let main_element = &body.children[0];
  let button = &main_element.children[0];
  assert_eq!(button.attributes.len(), 3);
  assert_eq!(button.attributes[0].value.as_ref().unwrap().quote, QuoteStyle::Double);
  assert!(button.attributes[2].value.is_none());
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
  let source = "<script>const ok = a < b && c > d;</script>";
  let document = parse_html(source);
  assert_eq!(document.errors.len(), 0);
  assert_eq!(document.roots[0].tag, "script");
  assert_eq!(document.roots[0].text_content, "const ok = a < b && c > d;");
}

fn assert_element_spans_valid(source: &str, elements: &[super::HtmlElement]) {
  for element in elements {
    assert!(element.tag_span.end() <= source.len());
    assert!(source.is_char_boundary(element.tag_span.start()));
    assert!(source.is_char_boundary(element.tag_span.end()));
    for attribute in &element.attributes {
      assert!(attribute.span.end() <= source.len());
      assert!(source.is_char_boundary(attribute.span.start()));
      assert!(source.is_char_boundary(attribute.span.end()));
      assert!(source.is_char_boundary(attribute.name_span.start()));
      assert!(source.is_char_boundary(attribute.name_span.end()));
      if let Some(value) = &attribute.value {
        assert!(value.span.end() <= source.len());
        assert!(source.is_char_boundary(value.span.start()));
        assert!(source.is_char_boundary(value.span.end()));
      }
    }
    assert_element_spans_valid(source, &element.children);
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
    for (offset, _) in sample.char_indices() {
      let prefix = &sample[..offset];
      let document = parse_html(prefix);
      if let Some(doctype) = &document.doctype {
        assert!(doctype.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(doctype.span.start()));
        assert!(prefix.is_char_boundary(doctype.span.end()));
      }
      for error in &document.errors {
        assert!(error.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(error.span.start()));
        assert!(prefix.is_char_boundary(error.span.end()));
      }
      assert_element_spans_valid(prefix, &document.roots);
    }
  }
}
