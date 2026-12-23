use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_rule(source: &str) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diagnostics = Vec::new();
  check(&RepoPath::new("src/demo.ts"), source, &parsed.program, &mut diagnostics);
  diagnostics
}

#[test]
fn allows_cssom_style_properties_and_allowlisted_url_sinks() {
  let source = "\
el.style.backgroundColor = 'black';
el.style.setProperty('--color-fg', 'white');
el.setAttribute('aria-label', 'Settings');
anchor.href = 'https://example.com';
anchor.href = '/docs';
anchor.href = './local.png';
anchor.href = URL.createObjectURL(blob);
anchor.href = validateSafeUrl(raw);
window.open(toSafeUrl(raw), '_blank');
Object.assign(target, source);
text.replace('a', 'b');
";
  assert_eq!(run_rule(source).len(), 0);
}

#[test]
fn rejects_inline_style_css_text_set_attribute_srcdoc_and_unsafe_url_sinks() {
  let source = "\
el.style.cssText = 'color: red';
el['style']['cssText'] = 'color: blue';
el.setAttribute('STYLE', 'color: red');
el.setAttributeNS(null, 'style', 'color: red');
frame.srcdoc = '<p>hi</p>';
frame.setAttribute('srcdoc', '<p>hi</p>');
anchor.href = 'javascript:alert(1)';
anchor.href = '//evil.example/x';
anchor.href = userUrl;
window.location = userUrl;
location.assign(userUrl);
window.open(userUrl);
";
  let diagnostics = run_rule(source);
  assert!(diagnostics.iter().all(|d| d.span.is_some()));
  let style_count = diagnostics.iter().filter(|d| d.rule == "ts-no-inline-style-attribute").count();
  let url_count = diagnostics.iter().filter(|d| d.rule == "ts-safe-url-sink").count();
  assert_eq!(style_count, 4, "got: {diagnostics:?}");
  assert_eq!(url_count, 8, "got: {diagnostics:?}");
}
