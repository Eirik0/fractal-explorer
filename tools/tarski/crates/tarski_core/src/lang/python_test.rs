use super::{check_python_file, check_python_proof_refs, count_python_suppressions};
use crate::config::{ProofsConfig, TarskiConfig};
use crate::diagnostics::RepoPath;
use crate::rules::proof_symbols::ProofCorpus;
use crate::rules::proofs::ProofRefTracker;

#[test]
fn checks_python_proof_ref_comments_and_ast_rules_via_single_parse_slot() {
  let demo_path = RepoPath::new("tools/demo.py");
  let source = "# proof-ref: math_01#missing-theorem\ndef _priv() -> None:\n  pass\n\ndef pub_fn() -> None:\n  _priv()\n";
  let corpus = ProofCorpus::default();
  let proofs = ProofsConfig::default();
  let config = TarskiConfig::default();
  let mut tracker = ProofRefTracker::new(&corpus, &proofs);
  let mut diagnostics = Vec::new();
  check_python_file(&demo_path, source, &config, Some(&mut tracker), &mut diagnostics);
  assert!(diagnostics.iter().any(|d| d.rule == "proof-ref-anchor"), "{diagnostics:?}");
  assert!(
    diagnostics.iter().any(|d| d.rule == "py-public-first" && d.span.is_some()),
    "{diagnostics:?}"
  );

  let mut proof_only_tracker = ProofRefTracker::new(&corpus, &proofs);
  let mut proof_only_diagnostics = Vec::new();
  check_python_proof_refs(&demo_path, source, &mut proof_only_tracker, &mut proof_only_diagnostics);
  assert_eq!(proof_only_diagnostics.len(), 1, "{proof_only_diagnostics:?}");
  assert_eq!(proof_only_diagnostics[0].rule, "proof-ref-anchor");
}

#[test]
fn syntax_errors_and_arbitrary_malformed_inputs_are_total_and_preserve_comment_checks() {
  let config = TarskiConfig::default();
  let broken_with_noqa = "# noqa: F401\ndef broken(:\n  pass\n";
  let mut diagnostics = Vec::new();
  check_python_file(
    &RepoPath::new("tools/broken.py"),
    broken_with_noqa,
    &config,
    None,
    &mut diagnostics,
  );
  assert!(
    diagnostics.iter().any(|d| d.rule == "no-suppression" && d.span.is_some()),
    "{diagnostics:?}"
  );
  assert!(
    diagnostics.iter().any(|d| d.rule == "py-syntax-error" && d.span.is_some()),
    "{diagnostics:?}"
  );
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
    check_python_file(&fuzz_path, specimen, &config, None, &mut out);
    for diagnostic in &out {
      assert_eq!(diagnostic.file.as_str(), "tools/fuzz_sample.py");
      assert!(diagnostic.line >= 1);
      if let Some(span) = diagnostic.span {
        assert!(span.start() <= span.end());
        assert!(span.end() <= specimen.len());
        assert!(specimen.is_char_boundary(span.start()));
        assert!(specimen.is_char_boundary(span.end()));
      }
    }
  }
}
