use super::check_ts_file;
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

fn run_ts_file(rel: &str, src: &str) -> Vec<Diagnostic> {
  let cfg = TarskiConfig::default();
  let corpus = ProofCorpus::default();
  let mut tracker = ProofRefTracker::new(&corpus, &cfg.proofs);
  let mut diags = Vec::new();
  check_ts_file(&RepoPath::new(rel), src, &cfg, Some(&mut tracker), &mut diags);
  diags
}

#[test]
fn scopes_config_test_and_api_contract_ts_ast_rules_accurately() {
  let cfg_src = "export default { drop_console: true, pure_funcs: ['assert'] };\n";
  let cfg_diags = run_ts_file("ui/tool.config.ts", cfg_src);
  assert_eq!(cfg_diags.len(), 0, "{cfg_diags:?}");

  let test_src = "\
import assert from 'node:assert/strict';

export function runCheck(): void {
  assert(computeValue() === 1);
  JSON.stringify({ ok: true });
}
";
  let test_diags = run_ts_file("ui/src/demo_test.ts", test_src);
  assert_eq!(test_diags.len(), 0, "{test_diags:?}");

  let bad_api = "export interface Payload {\n  count: number;\n}\n";
  let api_diags = run_ts_file("ui/src/wire_api.ts", bad_api);
  assert!(api_diags.iter().any(|d| d.rule == "ts-pure-api-contract"), "{api_diags:?}");

  let ambient_dts =
    "declare module 'host_sdk' {\n  export const HostSeverity: { readonly Error: number };\n}\n";
  assert_eq!(run_ts_file("tools/ext/src/host_ambient.d.ts", ambient_dts), Vec::new());
}

#[test]
fn emits_single_method_band_diagnostic_with_span_on_prod_and_skips_test_classes() {
  let src = "\
export class Demo {
  public first(): void {}

  constructor() {}
}
";
  let prod_diags = run_ts_file("ui/src/demo.ts", src);
  assert_eq!(prod_diags.len(), 1, "expected single outline diagnostic: {prod_diags:?}");
  assert_eq!(prod_diags[0].rule, "ts-constructor-first");
  assert!(prod_diags[0].span.is_some());

  let test_diags = run_ts_file("ui/src/demo_test.ts", src);
  assert_eq!(
    test_diags.len(),
    0,
    "expected prod-only method-band outline symmetry: {test_diags:?}"
  );
}
