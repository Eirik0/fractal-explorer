use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::{Diagnostic, RepoPath, apply_text_edits, select_non_overlapping_edits};

fn run_rule(source: &str) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diagnostics = Vec::new();
  check(&RepoPath::new("src/demo.ts"), source, &parsed.program, &mut diagnostics);
  diagnostics
}

#[test]
fn accepts_compact_groups_overloads_and_spaced_declarations() {
  let source = "\
import { a } from './a.ts';
import { b } from './b.ts';

const ONE = 1;
const TWO = 2;
type AliasA = string;
type AliasB = number;

export interface MultiLine {
  readonly a: number;
}

export function overload(x: string): string;
export function overload(x: number): number;
export function overload(x: string | number): string | number {
  const step = (v: number): number => v + 1;
  const next = step(1);
  return typeof x === 'number' ? next : x;
}

export class Box {
  readonly #a = 1;
  readonly #b = 2;

  readonly #tick = (): void => {
    this.#run();
  };

  constructor() {}

  #run(): void {}
}
";
  assert_eq!(run_rule(source).len(), 0);
}

#[test]
fn flags_missing_blank_lines_across_program_block_and_class_scopes() {
  let source = "\
import { a } from './a.ts';
export const fnA = (): number => 1;
export function fnB(): number {
  const x = 1;
  const blockFn = (): number => {
    return x;
  };
  return blockFn();
}
export class Widget {
  #x = 1;
  constructor() {}
  public run(): void {}
}
";
  let diagnostics = run_rule(source);
  assert!(diagnostics.iter().all(|d| d.rule == "ts-declaration-spacing" && d.span.is_some()));
  assert_eq!(diagnostics.len(), 7, "got: {diagnostics:?}");
}

#[test]
fn handles_asi_terminated_statements_ending_in_multi_byte_utf8_without_panicking() {
  let source = "const ratio = 'π'\nexport function compute(): string {\n  return ratio\n}\n";
  let diagnostics = run_rule(source);
  assert_eq!(diagnostics.len(), 1, "expected missing blank line before compute: {diagnostics:?}");
  assert_eq!(diagnostics[0].rule, "ts-declaration-spacing");
}

#[test]
fn emits_idempotent_blank_line_edits_preserving_leading_jsdoc_and_crlf() {
  let source = "const a = 1; // trailing on a\r\n/** Leading JSDoc for compute. */\r\nexport function compute(): number {\r\n  return a;\r\n}\r\nexport class Box {\r\n  #v = 1;\r\n  // Leading comment on constructor\r\n  constructor() {}\r\n}\r\n";
  let diagnostics = run_rule(source);
  assert_eq!(diagnostics.len(), 3, "{diagnostics:?}");
  let edits = select_non_overlapping_edits(source, &RepoPath::new("src/demo.ts"), &diagnostics);
  let fixed = apply_text_edits(source, &edits).unwrap();
  let expected = "const a = 1; // trailing on a\r\n\r\n/** Leading JSDoc for compute. */\r\nexport function compute(): number {\r\n  return a;\r\n}\r\n\r\nexport class Box {\r\n  #v = 1;\r\n\r\n  // Leading comment on constructor\r\n  constructor() {}\r\n}\r\n";
  assert_eq!(fixed, expected);
  assert!(run_rule(&fixed).is_empty(), "idempotency failed: {:?}", run_rule(&fixed));
}
