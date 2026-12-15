//! Governed Markdown language frontend (`md-fence-width` and `proof-ref:` verification).

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::config::{RepoLintConfig, line_number_at_offset};
use crate::diagnostics::Diagnostic;
use crate::rules::proofs::ProofRefTracker;

pub(super) fn check_markdown_file(
  file: (&str, &str),
  cfg: &RepoLintConfig,
  check_fences: bool,
  proof_tracker: Option<&ProofRefTracker<'_>>,
  diags: &mut Vec<Diagnostic>,
) {
  let (rel, content) = file;
  let proofs_prefix = cfg.proofs.dir_prefix();
  if !is_governed_markdown(rel, &proofs_prefix) {
    return;
  }
  if check_fences && (rel.starts_with("docs/") || rel.starts_with(&proofs_prefix)) {
    check_markdown_fences(rel, content, cfg.general.max_doc_fence_columns, diags);
  }
  if let Some(tracker) = proof_tracker {
    tracker.check_markdown(rel, content, diags);
  }
}

fn check_markdown_fences(rel: &str, markdown: &str, max_cols: usize, diags: &mut Vec<Diagnostic>) {
  let mut in_fenced = false;
  let mut fence_offset = 0usize;
  let mut code_buf = String::new();

  for (event, range) in Parser::new_ext(markdown, Options::all()).into_offset_iter() {
    match event {
      Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
        in_fenced = true;
        fence_offset = range.start;
        code_buf.clear();
      }
      Event::End(TagEnd::CodeBlock) if in_fenced => {
        in_fenced = false;
        let base_line = line_number_at_offset(markdown, fence_offset);
        for (idx, line) in code_buf.lines().enumerate() {
          let width = line.chars().count();
          if width > max_cols {
            diags.push(Diagnostic::error(
              rel,
              base_line + idx + 1,
              "md-fence-width",
              format!("Fenced code line is {width} columns (> {max_cols}-column limit)."),
            ));
          }
        }
      }
      Event::Text(t) if in_fenced => code_buf.push_str(&t),
      _ => {}
    }
  }
}

fn is_governed_markdown(rel: &str, proofs_prefix: &str) -> bool {
  matches!(rel, "AGENTS.md" | "README.md")
    || rel.starts_with("docs/")
    || rel.starts_with(".agents/")
    || rel.starts_with(proofs_prefix)
}

#[cfg(test)]
#[path = "markdown_test.rs"]
mod tests;
