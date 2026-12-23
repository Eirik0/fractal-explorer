use super::{CssNode, parse_stylesheet};

fn assert_node_spans_valid(source: &str, nodes: &[CssNode]) {
  for node in nodes {
    match node {
      CssNode::Rule(rule) => {
        assert!(rule.selector_span.end() <= source.len());
        assert!(source.is_char_boundary(rule.selector_span.start()));
        assert!(source.is_char_boundary(rule.selector_span.end()));
        for declaration in &rule.declarations {
          assert!(declaration.name_span.end() <= source.len());
          assert!(source.is_char_boundary(declaration.name_span.start()));
          assert!(source.is_char_boundary(declaration.name_span.end()));
          if let Some(important) = declaration.important_span {
            assert!(important.end() <= source.len());
            assert!(source.is_char_boundary(important.start()));
            assert!(source.is_char_boundary(important.end()));
          }
        }
        assert_node_spans_valid(source, &rule.nested);
      }
      CssNode::AtRule(at_rule) => {
        for declaration in &at_rule.declarations {
          assert!(declaration.name_span.end() <= source.len());
          assert!(source.is_char_boundary(declaration.name_span.start()));
          assert!(source.is_char_boundary(declaration.name_span.end()));
        }
        assert_node_spans_valid(source, &at_rule.items);
      }
    }
  }
}

#[test]
fn parses_rules_media_blocks_nested_media_and_important_spans() {
  let source = "\
:root {
  --color-fg: #fff;
}
.swatch {
  @media (prefers-reduced-motion: reduce) {
    transition: none;
  }
}
@media (pointer: coarse) {
  button {
    color: var(--color-fg) !important;
  }
}
";
  let sheet = parse_stylesheet(source);
  assert_eq!(sheet.errors.len(), 0, "unexpected errors: {:?}", sheet.errors);
  assert_eq!(sheet.items.len(), 3);

  let CssNode::Rule(swatch) = &sheet.items[1] else {
    panic!("expected swatch rule");
  };
  let CssNode::AtRule(nested_media) = &swatch.nested[0] else {
    panic!("expected nested media at-rule");
  };
  assert_eq!(nested_media.declarations.len(), 1);
  assert_eq!(nested_media.declarations[0].name, "transition");

  let CssNode::AtRule(media) = &sheet.items[2] else {
    panic!("expected media at-rule");
  };
  let CssNode::Rule(button) = &media.items[0] else {
    panic!("expected button rule inside media");
  };
  let important = button.declarations[0].important_span.expect("important span");
  assert_eq!(&source[important.start()..important.end()], "!important");
}

#[test]
fn parser_is_total_on_utf8_prefixes_and_malformed_fragments() {
  let corpus = [
    ".card { content: \"\\é — π\"; @media (prefers-reduced-motion: reduce) { transition: none; } }",
    "} ) ] @media (min-width: 1px { a { color; : red; width: calc(1px + 2px; } }",
    "a { color: white; /* oops",
    "a { font-family: \"sans-serif; }",
  ];
  for sample in corpus {
    for (offset, _) in sample.char_indices() {
      let prefix = &sample[..offset];
      let sheet = parse_stylesheet(prefix);
      for error in &sheet.errors {
        assert!(error.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(error.span.start()));
        assert!(prefix.is_char_boundary(error.span.end()));
      }
      assert_node_spans_valid(prefix, &sheet.items);
    }
  }
}
