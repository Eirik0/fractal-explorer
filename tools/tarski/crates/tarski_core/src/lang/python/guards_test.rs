use ruff_python_ast::PySourceType;

use super::{
  check_python_signatures_and_bodies,
  check_python_test_properties,
  python_file_has_executable_code,
};
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_guards(source: &str) -> Vec<Diagnostic> {
  let parsed = ruff_python_parser::parse_unchecked_source(source, PySourceType::Python);
  assert!(parsed.has_no_syntax_errors(), "{:?}", parsed.errors());
  let mut diagnostics = Vec::new();
  check_python_signatures_and_bodies(
    &RepoPath::new("tools/sample.py"),
    source,
    &parsed.syntax().body,
    &mut diagnostics,
  );
  diagnostics
}

fn run_test_properties(source: &str) -> Vec<Diagnostic> {
  let parsed = ruff_python_parser::parse_unchecked_source(source, PySourceType::Python);
  assert!(parsed.has_no_syntax_errors(), "{:?}", parsed.errors());
  let mut diagnostics = Vec::new();
  check_python_test_properties(
    &RepoPath::new("tools/sample_test.py"),
    source,
    &parsed.syntax().body,
    &mut diagnostics,
  );
  diagnostics
}

#[test]
fn distinguishes_executable_modules_from_protocols_stubs_and_data_only_files() {
  assert!(!python_file_has_executable_code(
    "from typing import Protocol\n\nclass Port(Protocol):\n  def run(self) -> None: ...\n"
  ));
  assert!(!python_file_has_executable_code(
    "def stub_fn() -> int:\n  \"\"\"Docstring.\"\"\"\n  ...\n"
  ));
  assert!(!python_file_has_executable_code("MAX_COUNT = 10\n"));
  assert!(!python_file_has_executable_code("x = 1\0"));
  assert!(python_file_has_executable_code("def run() -> int:\n  return 1\n"));
  assert!(python_file_has_executable_code(
    "class Worker:\n  def run(self) -> int:\n    return 1\n"
  ));
}

#[test]
fn enforces_keyword_only_bools_and_flat_named_definitions_exhaustively() {
  let valid = "\
def configure(name: str, *, fast: bool = False, strict: bool = True) -> bool:
  return _combine(fast, strict) and bool(name)

class Runner:
  def execute(self, force: bool, *, dry_run: bool = False) -> bool:
    return self._apply(force, dry_run)

  def _apply(self, a: bool, b: bool) -> bool:
    return a or b

def _combine(a: bool, b: bool) -> bool:
  predicate = lambda x: bool(x)
  return predicate(a and b)
";
  assert_eq!(run_guards(valid), Vec::new());

  let invalid = "\
def run_flags(fast: bool, strict: bool) -> int:
  def nested() -> int:
    return 1
  return nested() + int(fast) + int(strict)

class Service:
  def toggle(self, render: bool, split: bool = False) -> None:
    def inner() -> None:
      return None
    inner()
";
  let diagnostics = run_guards(invalid);
  assert!(diagnostics.iter().all(|d| d.span.is_some()), "{diagnostics:?}");
  let rules: Vec<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();
  assert_eq!(
    rules,
    vec![
      "no-ambiguous-bool-params",
      "no-nested-named-fns",
      "no-ambiguous-bool-params",
      "no-nested-named-fns",
    ]
  );

  for bool_count in 0..=5_usize {
    for keyword_only in [false, true] {
      let params: Vec<String> = (0..bool_count).map(|i| format!("flag_{i}: bool")).collect();
      let joined = params.join(", ");
      let signature =
        if keyword_only && !joined.is_empty() { format!("*, {joined}") } else { joined };
      let source = format!("def entry({signature}) -> None:\n  return None\n");
      let check = run_guards(&source);
      if !keyword_only && bool_count >= 2 {
        assert_eq!(check.len(), 1, "{source}");
        assert_eq!(check[0].rule, "no-ambiguous-bool-params");
      } else {
        assert!(check.is_empty(), "{source} -> {check:?}");
      }
    }
  }
}

#[test]
fn enforces_hypothesis_max_examples_bounds_and_tail_band_order() {
  let valid = "\
from hypothesis import given, settings, strategies as st

def test_point_case() -> None:
  assert 1 + 1 == 2

@settings(max_examples=40)
@given(x=st.integers())
def test_prop_case(x: int) -> None:
  assert x == x
";
  assert_eq!(run_test_properties(valid), Vec::new());

  let invalid = "\
from hypothesis import given, settings, strategies as st

@given(x=st.integers())
def test_unbounded_prop(x: int) -> None:
  assert x == x

@settings(max_examples=250)
@given(x=st.integers())
def test_excessive_prop(x: int) -> None:
  assert x == x

def test_trailing_unit() -> None:
  assert True

class TestTrailingSuite:
  def test_class_unit_after_prop(self) -> None:
    assert True
";
  let diagnostics = run_test_properties(invalid);
  assert!(diagnostics.iter().all(|d| d.span.is_some()), "{diagnostics:?}");
  let rules: Vec<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();
  assert_eq!(
    rules,
    vec!["prop-case-bound", "prop-case-bound", "test-prop-tail-band", "test-prop-tail-band"]
  );
}
