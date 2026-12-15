//! Python language frontend slot (`proof-ref:` scanning; Python AST outline/hygiene checks live
//! in `tools/py_repo_lint/`).

use crate::diagnostics::Diagnostic;
use crate::rules::comments::is_test_like_path;
use crate::rules::proofs::ProofRefTracker;

pub(super) fn check_python_file(
  rel: &str,
  content: &str,
  proof_tracker: &mut ProofRefTracker<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  let is_test = is_test_like_path(rel);
  proof_tracker.check_python(rel, content, !is_test, diags);
}

#[cfg(test)]
#[path = "python_test.rs"]
mod tests;
