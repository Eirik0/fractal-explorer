use std::collections::BTreeSet;

use super::{CrateMountMap, RustFileContext, check_rust_file};
use crate::config::TarskiConfig;
use crate::diagnostics::RepoPath;
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

#[test]
fn single_parse_rust_frontend_runs_spacing_outline_and_hygiene_together() {
  let source = "\
fn helper() {}
pub fn entry(flag_a: bool, flag_b: bool) {
  let _ = (flag_a, flag_b);
  helper();
}
";
  let config = TarskiConfig::default();
  let roots = BTreeSet::new();
  let context = RustFileContext { config: &config, crate_roots: &roots, external_crates: None };
  let corpus = ProofCorpus::default();
  let mut tracker = ProofRefTracker::new(&corpus, &config.proofs);
  let mut mounted = CrateMountMap::new();
  let mut diagnostics = Vec::new();
  check_rust_file(
    (&RepoPath::new("crates/core/src/lib.rs"), source),
    &context,
    &mut mounted,
    Some(&mut tracker),
    &mut diagnostics,
  );

  let rules: BTreeSet<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();
  assert!(rules.contains("rust-item-spacing"), "{diagnostics:?}");
  assert!(rules.contains("rust-public-first"), "{diagnostics:?}");
  assert!(rules.contains("no-ambiguous-bool-params"), "{diagnostics:?}");
}
