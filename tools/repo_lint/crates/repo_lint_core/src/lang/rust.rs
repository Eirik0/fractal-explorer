//! Single-parse Rust language frontend combining comments, `proof-ref:`, spacing, outline,
//! attributes, doc-link, and AST hygiene checks in one `syn::parse_file` pass.

mod attrs;
mod docs;
mod hygiene;
mod outline;
mod spacing;

use std::collections::BTreeSet;

pub(super) use self::hygiene::CrateMountMap;
use self::hygiene::RustHygieneContext;
use crate::config::RepoLintConfig;
use crate::diagnostics::Diagnostic;
use crate::rules::comments::{check_comment_text, is_test_like_path, scan_rust_comments};
use crate::rules::proofs::ProofRefTracker;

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
  let comments = scan_rust_comments(content);
  for (line, text) in &comments {
    check_comment_text(rel, *line, text, diags);
  }
  if let Some(tracker) = proof_tracker {
    tracker.check_rust_comments((rel, content), &comments, !is_test, diags);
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

  spacing::check_rust_item_spacing(rel, content, &parsed, diags);
  if is_test {
    attrs::check_rust_attr_order_and_derives(rel, &parsed, diags);
  } else {
    outline::check_rust_outline(rel, &parsed, ctx.external_crates, diags);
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
  let comments = scan_rust_comments(content);
  proof_tracker.check_rust_comments((rel, content), &comments, !is_test_like_path(rel), diags);
}

#[cfg(test)]
#[path = "rust_test.rs"]
mod tests;
