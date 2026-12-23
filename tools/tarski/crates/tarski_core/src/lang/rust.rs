//! Single-parse Rust language frontend combining comments, `proof-ref:`, spacing, outline,
//! attributes, doc-link, and AST hygiene checks in one `syn::parse_file` pass.

mod attribute_order;
mod attributes;
mod derives;
mod docs;
mod hygiene;
mod imports;
mod naming;
mod outline;
mod safety;
mod spacing;

use std::collections::BTreeSet;

pub(super) use self::hygiene::CrateMountMap;
use self::hygiene::{RustFileTestKind, RustHygieneContext};
use crate::config::TarskiConfig;
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};
use crate::rules::comments::{
  check_comment_text,
  is_test_like_path,
  is_test_suite_path,
  scan_rust_comment_spans,
};
use crate::rules::proofs::ProofRefTracker;
use crate::rules::text_fix::{LineIndex, SourceLineContext};

pub(super) struct RustFileContext<'a> {
  pub(super) config: &'a TarskiConfig,
  pub(super) crate_roots: &'a BTreeSet<String>,
  pub(super) external_crates: Option<&'a BTreeSet<String>>,
}

pub(super) fn check_rust_file(
  file: (&RepoPath, &str),
  context: &RustFileContext<'_>,
  mounted_paths_by_crate: &mut CrateMountMap,
  proof_tracker: Option<&mut ProofRefTracker<'_>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (path, source) = file;
  let is_test = is_test_like_path(path.as_str());
  let is_test_suite = is_test_suite_path(path.as_str());
  let spanned_comments = scan_rust_comment_spans(source);
  for entry in &spanned_comments {
    check_comment_text(path, entry.line, &entry.text, diagnostics);
  }
  if let Some(tracker) = proof_tracker {
    tracker.check_rust_comments((path, source), &spanned_comments, !is_test, diagnostics);
  }

  let parsed = match syn::parse_file(source) {
    Ok(file) => file,
    Err(error) => {
      diagnostics.push(Diagnostic::error(
        path,
        error.span().start().line.max(1),
        "rust-syntax-error",
        format!("Rust syntax error: {error}"),
      ));
      return;
    }
  };

  let line_index = LineIndex::new(source);
  let source_context = SourceLineContext { path, source, lines: &line_index };
  let comment_spans: Vec<ByteSpan> = spanned_comments.iter().map(|c| c.span).collect();
  spacing::check_rust_item_spacing(&source_context, &comment_spans, &parsed, diagnostics);
  naming::check_rust_naming(path, source, &parsed, context.config, diagnostics);
  if is_test_suite {
    attribute_order::check_rust_attribute_order(&source_context, &parsed, diagnostics);
    derives::check_rust_derives(&source_context, &parsed, diagnostics);
  } else {
    outline::check_rust_outline(&source_context, &parsed, context.external_crates, diagnostics);
  }
  if !is_test {
    safety::check_rust_safety(&source_context, &parsed, diagnostics);
  }
  let test_kind = if is_test_suite {
    RustFileTestKind::TestSuite
  } else if is_test {
    RustFileTestKind::TestHelper
  } else {
    RustFileTestKind::Prod
  };
  let hygiene_context =
    RustHygieneContext { config: context.config, crate_roots: context.crate_roots, test_kind };
  hygiene::check_rust_ast_hygiene(
    path,
    &parsed,
    &hygiene_context,
    mounted_paths_by_crate,
    diagnostics,
  );
}

pub(super) fn check_rust_proof_refs(
  file: (&RepoPath, &str),
  proof_tracker: &mut ProofRefTracker<'_>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (path, content) = file;
  let comments = scan_rust_comment_spans(content);
  proof_tracker.check_rust_comments(
    (path, content),
    &comments,
    !is_test_like_path(path.as_str()),
    diagnostics,
  );
}

#[cfg(test)]
#[path = "rust_test.rs"]
mod tests;
