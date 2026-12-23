use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_assert(source: &str) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diagnostics = Vec::new();
  check(&RepoPath::new("src/demo.ts"), source, &parsed.program, &mut diagnostics);
  diagnostics
}

#[test]
fn allows_pure_predicates_and_non_project_assert_imports() {
  let valid = "\
import { assert } from './assert.ts';
assert(Number.isFinite(width) && Array.isArray(items) && Object.is(a, b), 'valid');
";
  assert_eq!(run_assert(valid).len(), 0);

  let node_assert = "\
import assert from 'node:assert/strict';
assert(computeNextValue() === 1);
";
  assert_eq!(run_assert(node_assert).len(), 0);
}

#[test]
fn rejects_calls_mutations_aliases_and_namespace_calls() {
  let bad = "\
import * as checks from './assert.ts';
import { assert as invariant } from './assert.ts';
assert(computeNextValue() > 0, 'call');
assert(Number.isFinite(computeNextValue()), 'nested call');
invariant(count++ > 0, 'update');
checks.assert((x = 1) === 1, 'assign');
";
  let diagnostics = run_assert(bad);
  assert_eq!(diagnostics.len(), 4, "got: {diagnostics:?}");
  assert!(diagnostics.iter().all(|d| d.rule == "ts-no-side-effect-assert" && d.span.is_some()));
}
