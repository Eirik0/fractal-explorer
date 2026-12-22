use std::collections::BTreeSet;

use super::{CrateMountMap, RustFileContext, check_rust_file};
use crate::config::TarskiConfig;
use crate::diagnostics::RepoPath;
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

#[test]
fn single_parse_rust_frontend_runs_spacing_outline_and_hygiene_together() {
  let src = "\
fn helper() {}
pub fn entry(flag_a: bool, flag_b: bool) {
  let _ = (flag_a, flag_b);
  helper();
}
";
  let cfg = TarskiConfig::default();
  let roots = BTreeSet::new();
  let ctx = RustFileContext { cfg: &cfg, crate_roots: &roots, external_crates: None };
  let corpus = ProofCorpus::default();
  let mut tracker = ProofRefTracker::new(&corpus, &cfg.proofs);
  let mut mounted = CrateMountMap::new();
  let mut diags = Vec::new();
  check_rust_file(
    (&RepoPath::new("crates/core/src/lib.rs"), src),
    &ctx,
    &mut mounted,
    Some(&mut tracker),
    &mut diags,
  );

  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("rust-item-spacing"), "{diags:?}");
  assert!(rules.contains("rust-public-first"), "{diags:?}");
  assert!(rules.contains("no-ambiguous-bool-params"), "{diags:?}");
}
