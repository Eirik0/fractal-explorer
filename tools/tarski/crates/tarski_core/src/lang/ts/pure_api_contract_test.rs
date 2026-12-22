use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_api(src: &str, is_contract: bool) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, src, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diags = Vec::new();
  check(&RepoPath::new("src/demo_api.ts"), src, &parsed.program, is_contract, &mut diags);
  diags
}

#[test]
fn allows_deep_readonly_contracts_and_type_only_reexports() {
  let valid_contract = "\
import { type Base } from './base_api.ts';
export type { Base } from './base_api.ts';
export { type Extra } from './extra_api.ts';
export type * from './types_api.ts';
export const MAX_ITEMS = 16;
export interface Packet {
  readonly items: readonly number[];
  readonly pair: readonly [number, string];
  readonly base: Base;
}
";
  assert_eq!(run_api(valid_contract, true).len(), 0);

  let valid_consumer = "\
const msg: Msg = { kind: 1 };
worker.postMessage(msg);
JSON.stringify(msg);
";
  assert_eq!(run_api(valid_consumer, false).len(), 0);
}

#[test]
fn rejects_value_reexports_mutable_contracts_and_untyped_ffi_literals() {
  let bad_contract = "\
import { val } from './dep.ts';
export { val } from './dep.ts';
export * from './dep.ts';
export function sideEffect(): number { return val; }
export interface Bad {
  mutableProp_: number[];
  readonly tuple: [number, string];
  readonly map: Map<string, number>;
  readonly cb: () => void;
  [k: string]: unknown;
}
";
  let diags = run_api(bad_contract, true);
  assert!(diags.iter().all(|d| d.rule == "ts-pure-api-contract" && d.span.is_some()));
  assert!(diags.len() >= 10, "expected contract + re-export diagnostics, got: {diags:?}");

  let bad_consumer = "\
worker.postMessage({ kind: 1 });
structuredClone({ kind: 2 });
JSON.stringify({ kind: 3 });
";
  let consumer_diags = run_api(bad_consumer, false);
  assert_eq!(consumer_diags.len(), 3, "got: {consumer_diags:?}");
}
