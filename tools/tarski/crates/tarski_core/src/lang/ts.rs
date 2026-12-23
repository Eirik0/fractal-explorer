//! Single-parse TypeScript language frontend combining `proof-ref:`, outline, declaration spacing,
//! suppression/signature hygiene, and native `oxc_ast` rules in one `oxc_parser::Parser` pass.

mod class_encapsulation;
mod declaration_spacing;
mod dom_and_url;
mod hygiene;
mod identifier_case;
mod naming;
mod no_side_effect_assert;
mod outline;
mod pure_api_contract;
mod queries;

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use self::hygiene::TsHygieneScope;
pub use self::hygiene::is_allowed_ts_boundary_suppression;
use crate::config::{TarskiConfig, line_number_at_offset};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::comments::{is_test_like_path, is_test_suite_path};
use crate::rules::proofs::ProofRefTracker;

pub(crate) fn ts_file_uses_allowed_suppression(path: &RepoPath, content: &str) -> bool {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path.as_str()) else {
    return false;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if !parsed.diagnostics.is_empty() {
    // Avoid spurious `stale-suppression-exemption` noise while a TS file has a syntax error.
    return true;
  }
  hygiene::ts_program_uses_allowed_suppression(path.as_str(), content, &parsed.program)
}

pub(super) fn check_ts_file(
  path: &RepoPath,
  content: &str,
  config: &TarskiConfig,
  proof_tracker: Option<&mut ProofRefTracker<'_>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path.as_str()) else {
    return;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if let Some(first_error) = parsed.diagnostics.first() {
    let error_line = first_error.labels.as_ref().first().map_or(1, |label| {
      line_number_at_offset(content, usize::try_from(label.offset()).unwrap_or(0))
    });
    diagnostics.push(Diagnostic::error(
      path,
      error_line,
      "ts-syntax-error",
      format!("TypeScript syntax error: {first_error}"),
    ));
    return;
  }

  let is_test = is_test_like_path(path.as_str());
  let is_test_suite = is_test_suite_path(path.as_str());
  let is_config = path.file_name().contains(".config.");
  let is_api_contract = path.as_str().ends_with("_api.ts");
  let is_ambient_dts = path.as_str().ends_with(".d.ts");

  if let Some(tracker) = proof_tracker {
    tracker.check_ts_comments((path, content), &parsed.program.comments, !is_test, diagnostics);
  }
  if !is_test_suite && !is_ambient_dts {
    outline::check_ts_outline(path, content, &parsed.program, diagnostics);
  }
  hygiene::check_ts_ast_hygiene(
    (path, content),
    &parsed.program,
    config,
    TsHygieneScope { is_test, is_test_suite },
    diagnostics,
  );

  if !is_ambient_dts {
    class_encapsulation::check(path, content, &parsed.program, diagnostics);
    identifier_case::check(path, content, &parsed.program, is_config, diagnostics);
    naming::check(path, content, &parsed.program, config, diagnostics);
  }
  declaration_spacing::check(path, content, &parsed.program, diagnostics);

  if !is_config {
    dom_and_url::check(path, content, &parsed.program, diagnostics);
  }
  if !is_test {
    no_side_effect_assert::check(path, content, &parsed.program, diagnostics);
  }
  if !is_test && !is_config {
    pure_api_contract::check(path, content, &parsed.program, is_api_contract, diagnostics);
  }
}

pub(super) fn check_ts_proof_refs(
  path: &RepoPath,
  content: &str,
  proof_tracker: &mut ProofRefTracker<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path.as_str()) else {
    return;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if !parsed.diagnostics.is_empty() {
    return;
  }
  let is_test = is_test_like_path(path.as_str());
  proof_tracker.check_ts_comments((path, content), &parsed.program.comments, !is_test, diagnostics);
}

#[cfg(test)]
#[path = "ts_test.rs"]
mod tests;
