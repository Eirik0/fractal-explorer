//! Exact byte-span `<id>#<slug>` `proof-ref:` link resolution across Rust, TypeScript, Python,
//! and governed Markdown documents for LSP `textDocument/documentLink`.

use oxc_allocator::Allocator;
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;
use ruff_python_ast::token::TokenKind;
use ruff_python_ast::{PySourceType, PythonVersion};
use ruff_python_parser::ParseOptions;
use ruff_text_size::Ranged;

use super::comments::scan_rust_comment_spans;
use super::proof_symbols::{ProofCorpus, load_proof_corpus};
use super::proofs::{
  has_live_proof_ref,
  rust_doc_prefix,
  split_markdown_proof_raw_token,
  strip_plain_proof_ref,
  strip_proof_ref_pill,
  trim_markdown_proof_token_period,
};
use super::text_fix::LineIndex;
use crate::config::{ProofsConfig, TarskiConfig, is_governed_markdown};
use crate::diagnostics::{ByteSpan, RepoPath, TarskiError};
use crate::vfs::RepoVfs;

/// Resolved `<id>#<slug>` `proof-ref:` citation span inside a source or Markdown document.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ProofRefLink {
  pub span: ByteSpan,
  pub target_file: RepoPath,
  pub target_line: usize,
  pub target_id: String,
  pub target_slug: String,
  pub target_title: String,
}

pub(crate) fn resolve_proof_links_in_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
) -> Result<Vec<ProofRefLink>, TarskiError> {
  if !vfs.is_file(path) {
    return Ok(Vec::new());
  }
  let source = vfs.read_utf8(path)?;
  let marker = config.proofs.marker();
  if !source.contains(&marker) {
    return Ok(Vec::new());
  }

  let extension = path.extension().unwrap_or_default();
  let proofs_prefix = config.proofs.dir_prefix();
  let is_supported = extension.eq_ignore_ascii_case("rs")
    || extension.eq_ignore_ascii_case("ts")
    || extension.eq_ignore_ascii_case("py")
    || is_governed_markdown(path.as_str(), &proofs_prefix);
  if !is_supported {
    return Ok(Vec::new());
  }

  let corpus = load_proof_corpus(vfs, &config.proofs, &mut Vec::new())?;
  let mut links = Vec::new();
  if extension.eq_ignore_ascii_case("rs") {
    collect_rust_proof_links(source, &corpus, &config.proofs, &mut links);
  } else if extension.eq_ignore_ascii_case("ts") {
    collect_ts_proof_links(path.as_str(), source, &corpus, &config.proofs, &mut links);
  } else if extension.eq_ignore_ascii_case("py") {
    collect_python_proof_links(source, &corpus, &config.proofs, &mut links);
  } else if extension.eq_ignore_ascii_case("md") {
    collect_markdown_proof_links(source, &corpus, &config.proofs, &mut links);
  }
  links.sort();
  links.dedup();
  Ok(links)
}

fn collect_rust_proof_links(
  source: &str,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  links: &mut Vec<ProofRefLink>,
) {
  let marker = proofs.marker();
  let pill_prefix = proofs.pill_prefix();
  let plain_prefix = proofs.plain_prefix();

  for comment in scan_rust_comment_spans(source) {
    if comment.text.starts_with("/*") || !has_live_proof_ref(&comment.text, &marker) {
      continue;
    }
    let raw = &source[comment.span.start()..comment.span.end()];
    if let Some(doc_prefix) = rust_doc_prefix(raw) {
      let body_relative_start = doc_prefix.len();
      let body_slice = &raw[body_relative_start..];
      push_doc_pill_link(
        comment.span.start() + body_relative_start,
        body_slice,
        &pill_prefix,
        corpus,
        links,
      );
    } else if let Some(body_slice) = raw.strip_prefix("//") {
      push_plain_comment_link(comment.span.start() + 2, body_slice, &plain_prefix, corpus, links);
    }
  }
}

fn collect_ts_proof_links(
  path: &str,
  source: &str,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  links: &mut Vec<ProofRefLink>,
) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path) else {
    return;
  };
  let parsed = OxcParser::new(&allocator, source, source_type).parse();
  let marker = proofs.marker();
  let pill_prefix = proofs.pill_prefix();
  let plain_prefix = proofs.plain_prefix();

  for comment in &parsed.program.comments {
    let start = usize::try_from(comment.span.start).unwrap_or(0).min(source.len());
    let end = usize::try_from(comment.span.end).unwrap_or(start).min(source.len()).max(start);
    let raw = &source[start..end];
    if !has_live_proof_ref(raw, &marker) {
      continue;
    }
    if comment.is_line() {
      if let Some(body_slice) = raw.strip_prefix("//") {
        push_plain_comment_link(start + 2, body_slice, &plain_prefix, corpus, links);
      }
    } else if raw.starts_with("/**") {
      collect_jsdoc_block_links(start, raw, &pill_prefix, corpus, links);
    }
  }
}

fn collect_jsdoc_block_links(
  block_start: usize,
  raw: &str,
  pill_prefix: &str,
  corpus: &ProofCorpus,
  links: &mut Vec<ProofRefLink>,
) {
  let total_lines = raw.split('\n').count();
  let mut relative_offset = 0usize;
  for (line_index, raw_piece) in raw.split_inclusive('\n').enumerate() {
    let line_start = block_start + relative_offset;
    relative_offset += raw_piece.len();
    let line = raw_piece.trim_end_matches(['\r', '\n']);

    let mut slice_start = 0usize;
    let mut slice_end = line.len();
    let leading_whitespace = line.len() - line.trim_start().len();
    slice_start += leading_whitespace;

    if line_index == 0 && line[slice_start..].starts_with("/**") {
      slice_start += 3;
    } else if line_index > 0
      && line[slice_start..].starts_with('*')
      && !line[slice_start..].starts_with("*/")
    {
      slice_start += 1;
    }
    if line_index + 1 == total_lines && line[slice_start..slice_end].trim_end().ends_with("*/") {
      let trimmed_end = line[..slice_end].trim_end().len();
      slice_end = trimmed_end.saturating_sub(2).max(slice_start);
    }

    push_doc_pill_link(
      line_start + slice_start,
      &line[slice_start..slice_end],
      pill_prefix,
      corpus,
      links,
    );
  }
}

fn collect_python_proof_links(
  source: &str,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  links: &mut Vec<ProofRefLink>,
) {
  let options = ParseOptions::from(PySourceType::Python).with_target_version(PythonVersion::PY315);
  let parsed = ruff_python_parser::parse_unchecked(source, options);
  let marker = proofs.marker();
  let plain_prefix = proofs.plain_prefix();
  for token in parsed.tokens() {
    if token.kind() != TokenKind::Comment {
      continue;
    }
    let start = token.start().to_usize().min(source.len());
    let end = token.end().to_usize().min(source.len()).max(start);
    let raw = &source[start..end];
    if let Some(body) = raw.strip_prefix('#') {
      let clean = body.trim_end_matches('\r');
      if has_live_proof_ref(clean, &marker) {
        push_plain_comment_link(start + 1, clean, &plain_prefix, corpus, links);
      }
    }
  }
}

fn collect_markdown_proof_links(
  markdown: &str,
  corpus: &ProofCorpus,
  proofs: &ProofsConfig,
  links: &mut Vec<ProofRefLink>,
) {
  let marker = proofs.marker();
  let line_index = LineIndex::new(markdown);
  for line_no in 1..=line_index.line_count() {
    let line_start = line_index.line_start(line_no);
    let line = line_index.line_text(markdown, line_no);
    let mut offset = 0usize;
    while let Some(relative_offset) = line[offset..].find(&marker) {
      let absolute_offset = offset + relative_offset;
      let after_marker_offset = absolute_offset + marker.len();
      let after = &line[after_marker_offset..];
      offset = after_marker_offset;
      if after.starts_with('`') {
        continue;
      }
      let whitespace_len = after.len() - after.trim_start().len();
      let token_relative_start = after_marker_offset + whitespace_len;
      let raw_token = split_markdown_proof_raw_token(&line[token_relative_start..]);
      let token = trim_markdown_proof_token_period(raw_token);
      if !token.is_empty() && !token.contains('<') {
        try_push_resolved_link(
          ByteSpan::new(
            line_start + token_relative_start,
            line_start + token_relative_start + token.len(),
          ),
          token,
          corpus,
          links,
        );
      }
    }
  }
}

fn push_doc_pill_link(
  base_offset: usize,
  body_slice: &str,
  pill_prefix: &str,
  corpus: &ProofCorpus,
  links: &mut Vec<ProofRefLink>,
) {
  let leading_whitespace = body_slice.len() - body_slice.trim_start().len();
  let trimmed = body_slice.trim();
  let Some(target) = strip_proof_ref_pill(trimmed, pill_prefix) else {
    return;
  };
  let target_start = base_offset + leading_whitespace + pill_prefix.len();
  let span = ByteSpan::new(target_start, target_start + target.len());
  try_push_resolved_link(span, target, corpus, links);
}

fn push_plain_comment_link(
  base_offset: usize,
  body_slice: &str,
  plain_prefix: &str,
  corpus: &ProofCorpus,
  links: &mut Vec<ProofRefLink>,
) {
  let leading_whitespace = body_slice.len() - body_slice.trim_start().len();
  let trimmed = body_slice.trim();
  let Some(target) = strip_plain_proof_ref(trimmed, plain_prefix) else {
    return;
  };
  let target_start = base_offset + leading_whitespace + plain_prefix.len();
  let span = ByteSpan::new(target_start, target_start + target.len());
  try_push_resolved_link(span, target, corpus, links);
}

fn try_push_resolved_link(
  span: ByteSpan,
  token: &str,
  corpus: &ProofCorpus,
  links: &mut Vec<ProofRefLink>,
) {
  let Some((proof_id, slug)) = token.split_once('#') else {
    return;
  };
  let Some((target_file, target_line, target_title)) = corpus.resolve_target(proof_id, slug) else {
    return;
  };
  links.push(ProofRefLink {
    span,
    target_file: target_file.clone(),
    target_line,
    target_id: proof_id.to_owned(),
    target_slug: slug.to_owned(),
    target_title: target_title.to_owned(),
  });
}

#[cfg(test)]
#[path = "proof_links_test.rs"]
mod tests;
