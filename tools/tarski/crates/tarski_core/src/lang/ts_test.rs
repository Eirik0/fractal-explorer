use super::check_ts_file;
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

fn run_ts_file(path: &str, source: &str) -> Vec<Diagnostic> {
  let config = TarskiConfig::default();
  let corpus = ProofCorpus::default();
  let mut tracker = ProofRefTracker::new(&corpus, &config.proofs);
  let mut diagnostics = Vec::new();
  check_ts_file(&RepoPath::new(path), source, &config, Some(&mut tracker), &mut diagnostics);
  diagnostics
}

#[test]
fn scopes_config_test_and_api_contract_ts_ast_rules_accurately() {
  let config_source = "export default { drop_console: true, pure_funcs: ['assert'] };\n";
  let config_diagnostics = run_ts_file("ui/tool.config.ts", config_source);
  assert_eq!(config_diagnostics.len(), 0, "{config_diagnostics:?}");

  let test_source = "\
import assert from 'node:assert/strict';

export function runCheck(): void {
  assert(computeValue() === 1);
  JSON.stringify({ ok: true });
}
";
  let test_diagnostics = run_ts_file("ui/src/demo_test.ts", test_source);
  assert_eq!(test_diagnostics.len(), 0, "{test_diagnostics:?}");

  let bad_api = "export interface Payload {\n  count: number;\n}\n";
  let api_diagnostics = run_ts_file("ui/src/wire_api.ts", bad_api);
  assert!(api_diagnostics.iter().any(|d| d.rule == "ts-pure-api-contract"), "{api_diagnostics:?}");

  let ambient_dts =
    "declare module 'host_sdk' {\n  export const HostSeverity: { readonly Error: number };\n}\n";
  assert_eq!(run_ts_file("tools/ext/src/host_ambient.d.ts", ambient_dts), Vec::new());
}

#[test]
fn emits_single_method_band_diagnostic_with_span_on_prod_and_skips_test_classes() {
  let source = "\
export class Demo {
  public first(): void {}

  constructor() {}
}
";
  let prod_diagnostics = run_ts_file("ui/src/demo.ts", source);
  assert_eq!(prod_diagnostics.len(), 1, "expected single outline diagnostic: {prod_diagnostics:?}");
  assert_eq!(prod_diagnostics[0].rule, "ts-constructor-first");
  assert!(prod_diagnostics[0].span.is_some());

  let test_diagnostics = run_ts_file("ui/src/demo_test.ts", source);
  assert_eq!(
    test_diagnostics.len(),
    0,
    "expected prod-only method-band outline symmetry: {test_diagnostics:?}"
  );
}
