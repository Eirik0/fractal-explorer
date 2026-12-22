//! Single-parse Rust language frontend combining comments, `proof-ref:`, spacing, outline,
//! attributes, doc-link, and AST hygiene checks in one `syn::parse_file` pass.

mod attr_order;
mod attrs;
mod derives;
mod docs;
mod hygiene;
mod imports;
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
use crate::rules::text_fix::{LineIndex, SourceLineCtx};

pub(super) struct RustFileContext<'a> {
  pub(super) cfg: &'a TarskiConfig,
  pub(super) crate_roots: &'a BTreeSet<String>,
  pub(super) external_crates: Option<&'a BTreeSet<String>>,
}

pub(super) fn check_rust_file(
  file: (&RepoPath, &str),
  ctx: &RustFileContext<'_>,
  mounted_paths_by_crate: &mut CrateMountMap,
  proof_tracker: Option<&mut ProofRefTracker<'_>>,
  diags: &mut Vec<Diagnostic>,
) {
  let (rel, content) = file;
  let is_test = is_test_like_path(rel.as_str());
  let is_test_suite = is_test_suite_path(rel.as_str());
  let spanned_comments = scan_rust_comment_spans(content);
  for entry in &spanned_comments {
    check_comment_text(rel, entry.line, &entry.text, diags);
  }
  if let Some(tracker) = proof_tracker {
    tracker.check_rust_comments((rel, content), &spanned_comments, !is_test, diags);
  }

  let parsed = match syn::parse_file(content) {
    Ok(file) => file,
    Err(err) => {
      diags.push(Diagnostic::error(
        rel,
        err.span().start().line.max(1),
        "rust-syntax-error",
        format!("Rust syntax error: {err}"),
      ));
      return;
    }
  };

  let line_index = LineIndex::new(content);
  let src_ctx = SourceLineCtx { rel, source: content, lines: &line_index };
  let comment_spans: Vec<ByteSpan> = spanned_comments.iter().map(|c| c.span).collect();
  spacing::check_rust_item_spacing(&src_ctx, &comment_spans, &parsed, diags);
  if is_test_suite {
    attr_order::check_rust_attr_order(&src_ctx, &parsed, diags);
    derives::check_rust_derives(&src_ctx, &parsed, diags);
  } else {
    outline::check_rust_outline(&src_ctx, &parsed, ctx.external_crates, diags);
  }
  if !is_test {
    safety::check_rust_safety(&src_ctx, &parsed, diags);
  }
  let test_kind = if is_test_suite {
    RustFileTestKind::TestSuite
  } else if is_test {
    RustFileTestKind::TestHelper
  } else {
    RustFileTestKind::Prod
  };
  let hygiene_ctx = RustHygieneContext { cfg: ctx.cfg, crate_roots: ctx.crate_roots, test_kind };
  hygiene::check_rust_ast_hygiene(rel, &parsed, &hygiene_ctx, mounted_paths_by_crate, diags);
}

pub(super) fn check_rust_proof_refs(
  file: (&RepoPath, &str),
  proof_tracker: &mut ProofRefTracker<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  let (rel, content) = file;
  let comments = scan_rust_comment_spans(content);
  proof_tracker.check_rust_comments(
    (rel, content),
    &comments,
    !is_test_like_path(rel.as_str()),
    diags,
  );
}

#[cfg(test)]
#[path = "rust_test.rs"]
mod tests;
