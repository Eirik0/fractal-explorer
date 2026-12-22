//! Single-parse TypeScript language frontend combining `proof-ref:`, outline, declaration spacing,
//! suppression/signature hygiene, and native `oxc_ast` rules in one `oxc_parser::Parser` pass.

mod class_encapsulation;
mod declaration_spacing;
mod dom_and_url;
mod hygiene;
mod identifier_case;
mod no_side_effect_assert;
mod outline;
mod pure_api_contract;
mod queries;

use std::path::Path;

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use self::hygiene::TsHygieneScope;
pub use self::hygiene::is_allowed_ts_boundary_suppression;
use crate::config::{TarskiConfig, line_number_at_offset};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::comments::{is_test_like_path, is_test_suite_path};
use crate::rules::proofs::ProofRefTracker;

pub(crate) fn ts_file_uses_allowed_suppression(rel: &RepoPath, content: &str) -> bool {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel.as_str()) else {
    return false;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if !parsed.diagnostics.is_empty() {
    // Avoid spurious `stale-suppression-exemption` noise while a TS file has a syntax error.
    return true;
  }
  hygiene::ts_program_uses_allowed_suppression(rel.as_str(), content, &parsed.program)
}

pub(super) fn check_ts_file(
  rel: &RepoPath,
  content: &str,
  cfg: &TarskiConfig,
  proof_tracker: Option<&mut ProofRefTracker<'_>>,
  diags: &mut Vec<Diagnostic>,
) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel.as_str()) else {
    return;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if let Some(first_err) = parsed.diagnostics.first() {
    let err_line = first_err.labels.as_ref().first().map_or(1, |label| {
      line_number_at_offset(content, usize::try_from(label.offset()).unwrap_or(0))
    });
    diags.push(Diagnostic::error(
      rel,
      err_line,
      "ts-syntax-error",
      format!("TypeScript syntax error: {first_err}"),
    ));
    return;
  }

  let is_test = is_test_like_path(rel.as_str());
  let is_test_suite = is_test_suite_path(rel.as_str());
  let is_config = is_config_ts_path(rel.as_str());
  let is_api_contract = rel.as_str().ends_with("_api.ts");
  let is_ambient_dts = rel.as_str().ends_with(".d.ts");

  if let Some(tracker) = proof_tracker {
    tracker.check_ts_comments((rel, content), &parsed.program.comments, !is_test, diags);
  }
  if !is_test_suite && !is_ambient_dts {
    outline::check_ts_outline(rel, content, &parsed.program, diags);
  }
  hygiene::check_ts_ast_hygiene(
    (rel, content),
    &parsed.program,
    cfg,
    TsHygieneScope { is_test, is_test_suite },
    diags,
  );

  if !is_ambient_dts {
    class_encapsulation::check(rel, content, &parsed.program, diags);
    identifier_case::check(rel, content, &parsed.program, is_config, diags);
  }
  declaration_spacing::check(rel, content, &parsed.program, diags);

  if !is_config {
    dom_and_url::check(rel, content, &parsed.program, diags);
  }
  if !is_test {
    no_side_effect_assert::check(rel, content, &parsed.program, diags);
  }
  if !is_test && !is_config {
    pure_api_contract::check(rel, content, &parsed.program, is_api_contract, diags);
  }
}

pub(super) fn check_ts_proof_refs(
  rel: &RepoPath,
  content: &str,
  proof_tracker: &mut ProofRefTracker<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel.as_str()) else {
    return;
  };
  let parsed = Parser::new(&allocator, content, source_type).parse();
  if !parsed.diagnostics.is_empty() {
    return;
  }
  let is_test = is_test_like_path(rel.as_str());
  proof_tracker.check_ts_comments((rel, content), &parsed.program.comments, !is_test, diags);
}

fn is_config_ts_path(rel: &str) -> bool {
  Path::new(rel)
    .file_name()
    .and_then(|name| name.to_str())
    .is_some_and(|name| name.contains(".config."))
}

#[cfg(test)]
#[path = "ts_test.rs"]
mod tests;
