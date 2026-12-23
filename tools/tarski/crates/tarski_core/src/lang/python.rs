//! Single-parse Python 3.15 AST outline, signature/body hygiene, suppression, and `proof-ref:`
//! analyzer powered by `ruff_python_parser`.

mod guards;
mod hygiene;
mod naming;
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
  path: &RepoPath,
  content: &str,
  config: &TarskiConfig,
  proof_tracker: Option<&mut ProofRefTracker<'_>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let is_test = is_test_like_path(path.as_str());
  let is_test_suite = is_test_suite_path(path.as_str());
  let allow_report_any = config.topology.allowed_suppression_paths.contains(path.as_str());
  let parsed = parse_python_315(content);
  if let Some(tracker) = proof_tracker {
    tracker.check_python_comments((path, content), parsed.tokens(), !is_test, diagnostics);
  }
  check_python_comments_and_suppressions(
    path,
    content,
    parsed.tokens(),
    allow_report_any,
    diagnostics,
  );

  if let Some(error) = parsed.errors().first() {
    let (line, span) = line_and_span(content, error.location);
    diagnostics.push(
      Diagnostic::error(
        path,
        line,
        "py-syntax-error",
        format!("Python syntax error: {}", error.error),
      )
      .with_span(span),
    );
    return;
  }
  if let Some(error) = parsed.unsupported_syntax_errors().first() {
    let (line, span) = line_and_span(content, error.range());
    diagnostics.push(
      Diagnostic::error(path, line, "py-syntax-error", format!("Python syntax error: {error}"))
        .with_span(span),
    );
    return;
  }
  if let Some(null_index) = content.find('\0') {
    let line = line_number_at_offset(content, null_index);
    diagnostics.push(
      Diagnostic::error(
        path,
        line,
        "py-syntax-error",
        "Python syntax error: source code string cannot contain null bytes",
      )
      .with_span(ByteSpan::new(null_index, null_index + 1)),
    );
    return;
  }

  let body = &parsed.syntax().body;
  naming::check_python_naming(path, content, body, config, diagnostics);
  if is_test_suite {
    check_python_test_properties(path, content, body, diagnostics);
  } else {
    check_python_module_and_classes(path, content, body, diagnostics);
    check_python_signatures_and_bodies(path, content, body, diagnostics);
  }
}

pub(super) fn check_python_proof_refs(
  path: &RepoPath,
  content: &str,
  proof_tracker: &mut ProofRefTracker<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let parsed = parse_python_315(content);
  let is_test = is_test_like_path(path.as_str());
  proof_tracker.check_python_comments((path, content), parsed.tokens(), !is_test, diagnostics);
}

#[cfg(test)]
#[path = "python_test.rs"]
mod tests;
