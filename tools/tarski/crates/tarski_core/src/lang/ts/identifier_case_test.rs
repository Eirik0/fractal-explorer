use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_rule(src: &str, allow_object_keys: bool) -> Vec<Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, src, SourceType::ts()).parse();
  assert_eq!(parsed.diagnostics.len(), 0, "parse failed: {:?}", parsed.diagnostics);
  let mut diags = Vec::new();
  check(&RepoPath::new("src/demo.ts"), src, &parsed.program, allow_object_keys, &mut diags);
  diags
}

#[test]
fn accepts_valid_camel_pascal_upper_dimensions_and_config_keys() {
  let src = "\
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
  readonly #ctx = { '/ws': 1, 'content_type': 'json', okKey: 2 };
  constructor() {}
  public run(): number {
    return makeValue(MAX_ITEMS) + this.#ctx.okKey + Number(Boolean(WebGpuRenderer)) + Number(Boolean(create2DContext));
  }
}
";
  assert_eq!(run_rule(src, false).len(), 0);

  let cfg_src = "export default { drop_console: true, pure_funcs: ['assert'] };\n";
  assert_eq!(run_rule(cfg_src, true).len(), 0);
}

#[test]
fn rejects_bad_casing_across_types_consts_functions_params_and_members() {
  let src = "\
import { bad_import } from './dep.ts';

const badConst = 10;
const BAD_FN = (): number => 1;
export interface HTMLCanvas<TBadURL> {
  readonly bad_prop: TBadURL;
}
export function parseURL(bad_param: number): number {
  const local_var = bad_param + badConst + BAD_FN() + Number(Boolean(bad_import));
  return ({ bad_obj: local_var }).bad_obj;
}
";
  let diags = run_rule(src, false);
  assert!(diags.iter().all(|d| d.rule == "ts-identifier-case" && d.span.is_some()));
  assert!(diags.iter().any(|d| d.message.contains("Import 'bad_import'")));
  assert!(diags.iter().any(|d| d.message.contains("primitive constant 'badConst'")));
  assert!(diags.iter().any(|d| d.message.contains("function constant 'BAD_FN'")));
  assert!(diags.iter().any(|d| d.message.contains("Type or class 'HTMLCanvas'")));
  assert!(diags.iter().any(|d| d.message.contains("Type parameter 'TBadURL'")));
  assert!(diags.iter().any(|d| d.message.contains("Function 'parseURL'")));
  assert!(diags.iter().any(|d| d.message.contains("Parameter 'bad_param'")));
  assert!(diags.iter().any(|d| d.message.contains("Variable 'local_var'")));
  assert!(diags.iter().any(|d| d.message.contains("Member 'bad_prop'")));
  assert!(diags.iter().any(|d| d.message.contains("Member 'bad_obj'")));
}
