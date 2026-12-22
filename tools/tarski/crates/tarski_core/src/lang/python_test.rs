use super::{check_python_file, check_python_proof_refs, count_python_suppressions};
use crate::config::{ProofsConfig, TarskiConfig};
use crate::diagnostics::RepoPath;
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

#[test]
fn checks_python_proof_ref_comments_and_ast_rules_via_single_parse_slot() {
  let demo_path = RepoPath::new("tools/demo.py");
  let src = "# proof-ref: math_01#missing-theorem\ndef _priv() -> None:\n  pass\n\ndef pub_fn() -> None:\n  _priv()\n";
  let corpus = ProofCorpus::default();
  let proofs = ProofsConfig::default();
  let cfg = TarskiConfig::default();
  let mut tracker = ProofRefTracker::new(&corpus, &proofs);
  let mut diags = Vec::new();
  check_python_file(&demo_path, src, &cfg, Some(&mut tracker), &mut diags);
  assert!(diags.iter().any(|d| d.rule == "proof-ref-anchor"), "{diags:?}");
  assert!(diags.iter().any(|d| d.rule == "py-public-first" && d.span.is_some()), "{diags:?}");

  let mut proof_only_tracker = ProofRefTracker::new(&corpus, &proofs);
  let mut proof_only_diags = Vec::new();
  check_python_proof_refs(&demo_path, src, &mut proof_only_tracker, &mut proof_only_diags);
  assert_eq!(proof_only_diags.len(), 1, "{proof_only_diags:?}");
  assert_eq!(proof_only_diags[0].rule, "proof-ref-anchor");
}

#[test]
fn syntax_errors_and_arbitrary_malformed_inputs_are_total_and_preserve_comment_checks() {
  let cfg = TarskiConfig::default();
  let broken_with_noqa = "# noqa: F401\ndef broken(:\n  pass\n";
  let mut diags = Vec::new();
  check_python_file(&RepoPath::new("tools/broken.py"), broken_with_noqa, &cfg, None, &mut diags);
  assert!(diags.iter().any(|d| d.rule == "no-suppression" && d.span.is_some()), "{diags:?}");
  assert!(diags.iter().any(|d| d.rule == "py-syntax-error" && d.span.is_some()), "{diags:?}");
  assert_eq!(count_python_suppressions(broken_with_noqa, false), (0, 1));

  let fuzz_path = RepoPath::new("tools/fuzz_sample.py");
  let specimens = [
    "",
    "\0",
    "x = 1\0y = 2",
    "\"\"\"unclosed triple quote",
    "def f(a, *b, c=1, **d:\n",
    "   indentation_error = 1\n",
    "λ = 'unicode π 🚀'  # TODO: note\n",
  ];
  for specimen in specimens {
    let mut out = Vec::new();
    check_python_file(&fuzz_path, specimen, &cfg, None, &mut out);
    for diag in &out {
      assert_eq!(diag.file.as_str(), "tools/fuzz_sample.py");
      assert!(diag.line >= 1);
      if let Some(span) = diag.span {
        assert!(span.start() <= span.end());
        assert!(span.end() <= specimen.len());
        assert!(specimen.is_char_boundary(span.start()));
        assert!(specimen.is_char_boundary(span.end()));
      }
    }
  }
}
