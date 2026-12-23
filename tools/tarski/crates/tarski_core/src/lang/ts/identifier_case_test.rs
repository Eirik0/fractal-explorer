use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_rule(source: &str, allow_object_keys: bool) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diagnostics = Vec::new();
  check(
    &RepoPath::new("src/demo.ts"),
    source,
    &parsed.program,
    allow_object_keys,
    &mut diagnostics,
  );
  diagnostics
}

#[test]
fn accepts_valid_camel_pascal_upper_dimensions_and_config_keys() {
  let source = "\
import { MAX_ITEMS, WebGpuRenderer, create2DContext } from './dep.ts';

const LIMIT = 42;
const TAU = Math.PI * 2;
const MASK = ~0xff;
const TAG = '0' as const;
const makeValue = (_unused: number, _?: string): number => LIMIT + TAU + MASK + Number(TAG);

export interface Canvas2DState<T, TValue> {
  readonly xAxis: T;
  readonly value: TValue;
}

export class XAxisController {
  readonly #context = { '/ws': 1, 'content_type': 'json', okKey: 2 };
  constructor() {}
  public run(): number {
    return makeValue(MAX_ITEMS) + this.#context.okKey + Number(Boolean(WebGpuRenderer)) + Number(Boolean(create2DContext));
  }
}
";
  assert_eq!(run_rule(source, false).len(), 0);

  let config_source = "export default { drop_console: true, pure_funcs: ['assert'] };\n";
  assert_eq!(run_rule(config_source, true).len(), 0);
}

#[test]
fn rejects_bad_casing_across_types_consts_functions_params_and_members() {
  let source = "\
import { bad_import } from './dep.ts';

const badConst = 10;
const BAD_FN = (): number => 1;
export interface HTMLCanvas<TBadURL> {
  readonly bad_property: TBadURL;
}
export function parseURL(bad_param: number): number {
  const local_var = bad_param + badConst + BAD_FN() + Number(Boolean(bad_import));
  return ({ bad_obj: local_var }).bad_obj;
}
";
  let diagnostics = run_rule(source, false);
  assert!(diagnostics.iter().all(|d| d.rule == "ts-identifier-case" && d.span.is_some()));
  assert!(diagnostics.iter().any(|d| d.message.contains("Import 'bad_import'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("primitive constant 'badConst'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("function constant 'BAD_FN'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Type or class 'HTMLCanvas'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Type parameter 'TBadURL'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Function 'parseURL'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Parameter 'bad_param'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Variable 'local_var'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Member 'bad_property'")));
  assert!(diagnostics.iter().any(|d| d.message.contains("Member 'bad_obj'")));
}
