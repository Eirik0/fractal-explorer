use super::{CssTokenKind, tokenize_css};

#[test]
fn tokenizes_dimensions_percentages_functions_and_comments() {
  let src = "a { width: calc(100dvw - 20px); opacity: 40%; /* note */ }";
  let mut errors = Vec::new();
  let tokens = tokenize_css(src, &mut errors);
  assert_eq!(errors.len(), 0);
  assert!(tokens.iter().any(|tok| {
    matches!(&tok.kind, CssTokenKind::Dimension { number, unit } if number == "100" && unit == "dvw")
  }));
  assert!(tokens.iter().any(|tok| matches!(&tok.kind, CssTokenKind::Percentage(n) if n == "40")));
  assert!(tokens.iter().any(|tok| matches!(&tok.kind, CssTokenKind::Function(f) if f == "calc")));
}

#[test]
fn lexer_is_total_on_utf8_prefixes_and_escaped_multi_byte_strings() {
  let samples = [
    ".card { content: \"\\é — π\"; width: calc(100dvw - 20px); /* ✦ */ }",
    "a { font-family: \"sans-serif; }",
    "a { color: white; /* oops",
  ];
  for sample in samples {
    for (idx, _) in sample.char_indices() {
      let prefix = &sample[..idx];
      let mut errors = Vec::new();
      let tokens = tokenize_css(prefix, &mut errors);
      for tok in &tokens {
        assert!(tok.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(tok.span.start()));
        assert!(prefix.is_char_boundary(tok.span.end()));
      }
      for err in &errors {
        assert!(err.span.end() <= prefix.len());
        assert!(prefix.is_char_boundary(err.span.start()));
        assert!(prefix.is_char_boundary(err.span.end()));
      }
    }
  }
}
