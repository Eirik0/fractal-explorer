//! Governed Markdown language frontend (`md-fence-width` and `proof-ref:` verification).

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::config::{TarskiConfig, is_governed_markdown, line_number_at_offset};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::proofs::ProofRefTracker;

pub(super) fn check_markdown_file(
  file: (&RepoPath, &str),
  config: &TarskiConfig,
  check_fences: bool,
  proof_tracker: Option<&ProofRefTracker<'_>>,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (path, content) = file;
  let proofs_prefix = config.proofs.dir_prefix();
  if !is_governed_markdown(path.as_str(), &proofs_prefix) {
    return;
  }
  if check_fences
    && (path.as_str().starts_with("docs/") || path.as_str().starts_with(&proofs_prefix))
  {
    check_markdown_fences(path, content, config.general.max_doc_fence_columns, diagnostics);
  }
  if let Some(tracker) = proof_tracker {
    tracker.check_markdown(path, content, diagnostics);
  }
}

fn check_markdown_fences(
  path: &RepoPath,
  markdown: &str,
  max_columns: usize,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let mut in_fenced = false;
  let mut fence_offset = 0usize;
  let mut code_buffer = String::new();

  for (event, range) in Parser::new_ext(markdown, Options::all()).into_offset_iter() {
    match event {
      Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
        in_fenced = true;
        fence_offset = range.start;
        code_buffer.clear();
      }
      Event::End(TagEnd::CodeBlock) if in_fenced => {
        in_fenced = false;
        let base_line = line_number_at_offset(markdown, fence_offset);
        for (i, line) in code_buffer.lines().enumerate() {
          let width = line.chars().count();
          if width > max_columns {
            diagnostics.push(Diagnostic::error(
              path,
              base_line + i + 1,
              "md-fence-width",
              format!("Fenced code line is {width} columns (> {max_columns}-column limit)."),
            ));
          }
        }
      }
      Event::Text(text) if in_fenced => code_buffer.push_str(&text),
      _ => {}
    }
  }
}

#[cfg(test)]
#[path = "markdown_test.rs"]
mod tests;
