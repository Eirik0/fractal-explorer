use super::check_python_file;
use crate::config::ProofsConfig;
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

#[test]
fn checks_python_proof_ref_comments_via_uniform_language_slot() {
  let src = "# proof-ref: math_01#missing-theorem\ndef run() -> None:\n    pass\n";
  let corpus = ProofCorpus::default();
  let proofs = ProofsConfig::default();
  let mut tracker = ProofRefTracker::new(&corpus, &proofs);
  let mut diags = Vec::new();
  check_python_file("tools/demo.py", src, &mut tracker, &mut diags);
  assert_eq!(diags.len(), 1, "{diags:?}");
  assert_eq!(diags[0].rule, "proof-ref-anchor");
}
