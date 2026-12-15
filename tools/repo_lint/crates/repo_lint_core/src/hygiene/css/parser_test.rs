use super::{CssNode, parse_stylesheet};

fn assert_node_spans_valid(source: &str, nodes: &[CssNode]) {
  for node in nodes {
    match node {
      CssNode::Rule(rule) => {
        assert!(rule.selector_span.end() <= source.len());
        assert!(source.is_char_boundary(rule.selector_span.start()));
        assert!(source.is_char_boundary(rule.selector_span.end()));
        for decl in &rule.declarations {
          assert!(decl.name_span.end() <= source.len());
          assert!(source.is_char_boundary(decl.name_span.start()));
          assert!(source.is_char_boundary(decl.name_span.end()));
          if let Some(imp) = decl.important_span {
            assert!(imp.end() <= source.len());
            assert!(source.is_char_boundary(imp.start()));
            assert!(source.is_char_boundary(imp.end()));
          }
        }
        assert_node_spans_valid(source, &rule.nested);
      }
      CssNode::AtRule(at_rule) => {
        for decl in &at_rule.declarations {
          assert!(decl.name_span.end() <= source.len());
          assert!(source.is_char_boundary(decl.name_span.start()));
          assert!(source.is_char_boundary(decl.name_span.end()));
        }
        assert_node_spans_valid(source, &at_rule.items);
      }
    }
  }
}

#[test]
fn parses_rules_media_blocks_nested_media_and_important_spans() {
  let src = "\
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
  let sheet = parse_stylesheet(src);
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
  let CssNode::Rule(btn) = &media.items[0] else {
    panic!("expected button rule inside media");
  };
  let imp = btn.declarations[0].important_span.expect("important span");
  assert_eq!(&src[imp.start()..imp.end()], "!important");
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
    for (idx, _) in sample.char_indices() {
      let prefix = &sample[..idx];
      let sheet = parse_stylesheet(prefix);
      for err in &sheet.errors {
        assert!(err.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(err.span.start()));
        assert!(prefix.is_char_boundary(err.span.end()));
      }
      assert_node_spans_valid(prefix, &sheet.items);
    }
  }
}
