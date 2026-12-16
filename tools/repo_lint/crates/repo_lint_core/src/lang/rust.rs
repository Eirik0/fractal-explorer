//! Single-parse Rust language frontend combining comments, `proof-ref:`, spacing, outline,
//! attributes, doc-link, and AST hygiene checks in one `syn::parse_file` pass.

mod attr_order;
mod attrs;
mod derives;
mod docs;
mod hygiene;
mod imports;
mod outline;
mod spacing;

use std::collections::BTreeSet;

pub(super) use self::hygiene::CrateMountMap;
use self::hygiene::RustHygieneContext;
use crate::config::RepoLintConfig;
use crate::diagnostics::{ByteSpan, Diagnostic};
use crate::rules::comments::{check_comment_text, is_test_like_path, scan_rust_comment_spans};
use crate::rules::proofs::ProofRefTracker;
use crate::rules::text_fix::{LineIndex, SourceLineCtx};

pub(super) struct RustFileContext<'a> {
  pub(super) cfg: &'a RepoLintConfig,
  pub(super) crate_roots: &'a BTreeSet<String>,
  pub(super) external_crates: Option<&'a BTreeSet<String>>,
}

pub(super) fn check_rust_file(
  file: (&str, &str),
  ctx: &RustFileContext<'_>,
  mounted_paths_by_crate: &mut CrateMountMap,
  proof_tracker: Option<&mut ProofRefTracker<'_>>,
  diags: &mut Vec<Diagnostic>,
) {
  let (rel, content) = file;
  let is_test = is_test_like_path(rel);
  let spanned_comments = scan_rust_comment_spans(content);
  for entry in &spanned_comments {
    check_comment_text(rel, entry.line, &entry.text, diags);
  }
  if let Some(tracker) = proof_tracker {
    let legacy: Vec<(usize, String)> =
      spanned_comments.iter().map(|c| (c.line, c.text.clone())).collect();
    tracker.check_rust_comments((rel, content), &legacy, !is_test, diags);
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
  if is_test {
    attr_order::check_rust_attr_order(&src_ctx, &parsed, diags);
    derives::check_rust_derives(&src_ctx, &parsed, diags);
  } else {
    outline::check_rust_outline(&src_ctx, &parsed, ctx.external_crates, diags);
  }
  let hygiene_ctx = RustHygieneContext { cfg: ctx.cfg, crate_roots: ctx.crate_roots };
  hygiene::check_rust_ast_hygiene(rel, &parsed, &hygiene_ctx, mounted_paths_by_crate, diags);
}

pub(super) fn check_rust_proof_refs(
  file: (&str, &str),
  proof_tracker: &mut ProofRefTracker<'_>,
  diags: &mut Vec<Diagnostic>,
) {
  let (rel, content) = file;
  let comments: Vec<(usize, String)> =
    scan_rust_comment_spans(content).into_iter().map(|c| (c.line, c.text)).collect();
  proof_tracker.check_rust_comments((rel, content), &comments, !is_test_like_path(rel), diags);
}

#[cfg(test)]
#[path = "rust_test.rs"]
mod tests;
