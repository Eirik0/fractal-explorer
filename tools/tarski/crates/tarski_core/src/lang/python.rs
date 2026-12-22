//! Single-parse Python 3.15 AST outline, signature/body hygiene, suppression, and `proof-ref:`
//! analyzer powered by `ruff_python_parser`.

mod guards;
mod hygiene;
mod outline;
mod syntax;

use ruff_text_size::Ranged;

pub(crate) use self::guards::python_file_has_executable_code;
use self::guards::{check_python_signatures_and_bodies, check_python_test_properties};
use self::hygiene::check_python_comments_and_suppressions;
pub use self::hygiene::count_python_suppressions;
use self::outline::check_python_module_and_classes;
use self::syntax::line_and_span;
pub(crate) use self::syntax::parse_python_315;
use crate::config::{TarskiConfig, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::rules::comments::{is_test_like_path, is_test_suite_path};
use crate::rules::proofs::ProofRefTracker;

pub(super) fn check_python_file(
  rel: &RepoPath,
  content: &str,
  cfg: &TarskiConfig,
  proof_tracker: Option<&mut ProofRefTracker<'_>>,
  diags: &mut Vec<Diagnostic>,
) {
  let is_test = is_test_like_path(rel.as_str());
  let is_test_suite = is_test_suite_path(rel.as_str());
  let allow_report_any = cfg.topology.allowed_suppression_paths.contains(rel.as_str());
  let parsed = parse_python_315(content);
  if let Some(tracker) = proof_tracker {
    tracker.check_python_comments((rel, content), parsed.tokens(), !is_test, diags);
  }
  check_python_comments_and_suppressions(rel, content, parsed.tokens(), allow_report_any, diags);

  if let Some(err) = parsed.errors().first() {
    let (line, span) = line_and_span(content, err.location);
    diags.push(
      Diagnostic::error(
        rel,
        line,
        "py-syntax-error",
        format!("Python syntax error: {}", err.error),
      )
      .with_span(span),
    );
    return;
  }
  if let Some(err) = parsed.unsupported_syntax_errors().first() {
    let (line, span) = line_and_span(content, err.range());
    diags.push(
      Diagnostic::error(rel, line, "py-syntax-error", format!("Python syntax error: {err}"))
        .with_span(span),
    );
    return;
  }
  if let Some(nul_idx) = content.find('\0') {
    let line = line_number_at_offset(content, nul_idx);
    diags.push(
      Diagnostic::error(
        rel,
        line,
        "py-syntax-error",
        "Python syntax error: source code string cannot contain null bytes",
      )
      .with_span(ByteSpan::new(nul_idx, nul_idx + 1)),
    );
    return;
  }

  let body = &parsed.syntax().body;
  if is_test_suite {
    check_python_test_properties(rel, content, body, diags);
  } else {
    check_python_module_and_classes(rel, content, body, diags);
    check_python_signatures_and_bodies(rel, content, body, diags);
  }
}

pub(super) fn check_python_proof_refs(
  rel: &RepoPath,
  content: &str,
  proof_tracker: &mut ProofRefTracker<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  let parsed = parse_python_315(content);
  let is_test = is_test_like_path(rel.as_str());
  proof_tracker.check_python_comments((rel, content), parsed.tokens(), !is_test, diags);
}

#[cfg(test)]
#[path = "python_test.rs"]
mod tests;
