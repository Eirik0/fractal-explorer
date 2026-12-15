//! Short `<id>#<slug>` `doc-ref:` grammar and GFM heading slug extractor.

use std::collections::BTreeSet;

use oxc_allocator::Allocator;
use oxc_parser::Parser as OxcParser;
use oxc_span::SourceType;
use pulldown_cmark::{Event, Options, Parser as MdParser, Tag, TagEnd};

use super::proof_symbols::{ProofCorpus, TheoremKeySet, slugify_gfm};
use crate::config::line_number_at_offset;
use crate::diagnostics::Diagnostic;
use crate::hygiene::scan_rust_comments;

const DOC_REF_MARKER: &str = "doc-ref:";
const DOC_REF_PILL_PREFIX: &str = "`doc-ref: ";
const DOC_REF_PLAIN_PREFIX: &str = "doc-ref: ";

pub(super) struct DocRefTracker<'a> {
  corpus: &'a ProofCorpus,
  cited: TheoremKeySet,
}

impl<'a> DocRefTracker<'a> {
  pub(super) const fn new(corpus: &'a ProofCorpus) -> Self {
    Self { corpus, cited: TheoremKeySet::new() }
  }

  pub(super) fn into_cited(self) -> TheoremKeySet {
    self.cited
  }

  pub(super) fn check_rust(
    &mut self,
    rel: &str,
    source: &str,
    record_non_test: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    if !source.contains(DOC_REF_MARKER) {
      return;
    }
    let lines: Vec<&str> = source.lines().collect();
    for (start_line, comment) in scan_rust_comments(source) {
      if !has_live_doc_ref(&comment) {
        continue;
      }
      if comment.starts_with("/*") {
        diags.push(Diagnostic::error(
          rel,
          start_line,
          "doc-ref-anchor",
          "Rust `doc-ref:` citations must use `///`, `//!`, or `//` line comments rather than block comments.",
        ));
        continue;
      }
      if let Some(prefix) = rust_doc_prefix(&comment) {
        let body = comment[prefix.len()..].trim();
        let prev = prev_rust_doc_body(&lines, start_line, prefix);
        self.check_doc_pill_line((rel, start_line), (body, prev), record_non_test, diags);
      } else {
        let body = comment.strip_prefix("//").unwrap_or(&comment).trim();
        self.check_plain_line((rel, start_line), (body, "//"), record_non_test, diags);
      }
    }
  }

  pub(super) fn check_ts(
    &mut self,
    rel: &str,
    source: &str,
    record_non_test: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    if !source.contains(DOC_REF_MARKER) {
      return;
    }
    let allocator = Allocator::default();
    let Ok(source_type) = SourceType::from_path(rel) else {
      return;
    };
    let parsed = OxcParser::new(&allocator, source, source_type).parse();
    for comment in &parsed.program.comments {
      let start = usize::try_from(comment.span.start).unwrap_or(0);
      let end = usize::try_from(comment.span.end).unwrap_or(0).min(source.len());
      let raw = &source[start.min(end)..end];
      if !has_live_doc_ref(raw) {
        continue;
      }
      let base_line = line_number_at_offset(source, start);
      if comment.is_line() {
        let body = raw.strip_prefix("//").unwrap_or(raw).trim();
        self.check_plain_line((rel, base_line), (body, "//"), record_non_test, diags);
      } else if raw.starts_with("/**") {
        self.check_ts_jsdoc_block((rel, base_line), raw, record_non_test, diags);
      } else {
        diags.push(Diagnostic::error(
          rel,
          base_line,
          "doc-ref-anchor",
          "TypeScript `doc-ref:` citations must use `/** ... */` JSDoc pills or standalone `// doc-ref: <id>#<slug>` comments.",
        ));
      }
    }
  }

  pub(super) fn check_python(
    &mut self,
    rel: &str,
    source: &str,
    record_non_test: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    if !source.contains(DOC_REF_MARKER) {
      return;
    }
    for (line_no, body) in scan_python_hash_comments(source) {
      if has_live_doc_ref(&body) {
        self.check_plain_line((rel, line_no), (body.trim(), "#"), record_non_test, diags);
      }
    }
  }

  pub(super) fn check_markdown(&self, rel: &str, markdown: &str, diags: &mut Vec<Diagnostic>) {
    if !markdown.contains(DOC_REF_MARKER) {
      return;
    }
    for (idx, line) in markdown.lines().enumerate() {
      validate_markdown_doc_ref_line(rel, idx + 1, line, self.corpus, diags);
    }
  }

  fn check_ts_jsdoc_block(
    &mut self,
    loc: (&str, usize),
    raw: &str,
    record_citation: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    let (rel, base_line) = loc;
    let mut prev_body: Option<String> = None;
    let total_lines = raw.lines().count();
    for (offset, raw_line) in raw.lines().enumerate() {
      let mut s = raw_line.trim();
      if offset == 0 {
        s = s.strip_prefix("/**").unwrap_or(s).trim_start();
      }
      if offset + 1 == total_lines {
        s = s.strip_suffix("*/").unwrap_or(s).trim_end();
      }
      if offset > 0 {
        s = s.strip_prefix('*').unwrap_or(s).trim();
      }
      if has_live_doc_ref(s) {
        self.check_doc_pill_line(
          (rel, base_line + offset),
          (s, prev_body.as_deref()),
          record_citation,
          diags,
        );
      }
      if (offset > 0 && !(offset + 1 == total_lines && s.is_empty()))
        || (offset == 0 && !s.is_empty())
      {
        prev_body = Some(s.to_owned());
      }
    }
  }

  fn check_doc_pill_line(
    &mut self,
    loc: (&str, usize),
    bodies: (&str, Option<&str>),
    record_citation: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    let (rel, line) = loc;
    let (body, prev_doc_body) = bodies;
    let Some(target) = strip_doc_ref_pill(body) else {
      diags.push(Diagnostic::error(
        rel,
        line,
        "doc-ref-anchor",
        "Doc-comment `doc-ref:` must be an exact whole-line `` `doc-ref: <id>#<slug>` `` pill with zero `See `, parens, or trailing period.",
      ));
      return;
    };
    if let Some(prev) = prev_doc_body
      && !prev.is_empty()
      && strip_doc_ref_pill(prev).is_none()
    {
      diags.push(Diagnostic::error(
        rel,
        line,
        "doc-ref-anchor",
        "Doc-comment `` `doc-ref: <id>#<slug>` `` pill must be preceded by a blank doc-comment separator line or adjacent `doc-ref:` pill.",
      ));
    }
    self.validate_target(loc, target, record_citation, diags);
  }

  fn check_plain_line(
    &mut self,
    loc: (&str, usize),
    comment: (&str, &str),
    record_citation: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    let (rel, line) = loc;
    let (body, marker) = comment;
    let Some(target) = body.strip_prefix(DOC_REF_PLAIN_PREFIX) else {
      diags.push(Diagnostic::error(
        rel,
        line,
        "doc-ref-anchor",
        format!(
          "Plain comment `doc-ref:` must be a standalone `{marker} doc-ref: <id>#<slug>` line with zero backticks, parens, `See `, or trailing period."
        ),
      ));
      return;
    };
    if target.is_empty()
      || target.chars().any(char::is_whitespace)
      || target.contains(['`', '(', ')', ',', ';'])
      || target.ends_with('.')
    {
      diags.push(Diagnostic::error(
        rel,
        line,
        "doc-ref-anchor",
        format!(
          "Plain comment `doc-ref:` must be a standalone `{marker} doc-ref: <id>#<slug>` line with zero backticks, parens, or trailing period."
        ),
      ));
      return;
    }
    self.validate_target(loc, target, record_citation, diags);
  }

  fn validate_target(
    &mut self,
    loc: (&str, usize),
    token: &str,
    record_citation: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    if let Some(pair) = verify_short_target_against_corpus(loc, token, self.corpus, diags)
      && record_citation
    {
      self.cited.insert(pair);
    }
  }
}

#[must_use]
pub(crate) fn gfm_heading_slugs(markdown: &str) -> BTreeSet<String> {
  let mut slugs = BTreeSet::new();
  let mut in_heading = false;
  let mut heading_text = String::new();

  for event in MdParser::new_ext(markdown, Options::all()) {
    match event {
      Event::Start(Tag::Heading { .. }) => {
        in_heading = true;
        heading_text.clear();
      }
      Event::End(TagEnd::Heading(_)) => {
        in_heading = false;
        let slug = slugify_gfm(&heading_text);
        if !slug.is_empty() {
          slugs.insert(slug);
        }
      }
      Event::Text(t) | Event::Code(t) if in_heading => {
        heading_text.push_str(&t);
      }
      _ => {}
    }
  }
  slugs
}

fn has_live_doc_ref(text: &str) -> bool {
  let mut rest = text;
  while let Some(pos) = rest.find(DOC_REF_MARKER) {
    rest = &rest[pos + DOC_REF_MARKER.len()..];
    if !rest.starts_with('`') {
      return true;
    }
  }
  false
}

fn prev_rust_doc_body<'a>(lines: &[&'a str], start_line: usize, prefix: &str) -> Option<&'a str> {
  if start_line < 2 {
    return None;
  }
  let prev = lines.get(start_line - 2)?.trim_start();
  (rust_doc_prefix(prev) == Some(prefix)).then(|| prev[prefix.len()..].trim())
}

fn rust_doc_prefix(comment: &str) -> Option<&'static str> {
  if comment.starts_with("//!") {
    Some("//!")
  } else if comment.starts_with("///") && !comment.starts_with("////") {
    Some("///")
  } else {
    None
  }
}

fn strip_doc_ref_pill(trimmed: &str) -> Option<&str> {
  let inner = trimmed.strip_prefix(DOC_REF_PILL_PREFIX)?.strip_suffix('`')?;
  (!inner.is_empty()
    && !inner.contains('`')
    && !inner.chars().any(char::is_whitespace)
    && !inner.ends_with('.'))
  .then_some(inner)
}

fn scan_python_hash_comments(source: &str) -> Vec<(usize, String)> {
  let bytes = source.as_bytes();
  let mut out = Vec::new();
  let mut idx = 0usize;
  let mut line = 1usize;
  while idx < bytes.len() {
    let b = bytes[idx];
    if b == b'\n' {
      line += 1;
      idx += 1;
    } else if bytes[idx..].starts_with(b"\"\"\"") || bytes[idx..].starts_with(b"'''") {
      let delim = &bytes[idx..idx + 3];
      idx += 3;
      while idx < bytes.len() {
        if bytes[idx] == b'\n' {
          line += 1;
          idx += 1;
        } else if bytes[idx] == b'\\' {
          let (next_idx, nl) = advance_py_escape(bytes, idx);
          line += nl;
          idx = next_idx;
        } else if bytes[idx..].starts_with(delim) {
          idx += 3;
          break;
        } else {
          idx += 1;
        }
      }
    } else if matches!(b, b'"' | b'\'') {
      let quote = b;
      idx += 1;
      while idx < bytes.len() && bytes[idx] != b'\n' {
        if bytes[idx] == b'\\' {
          let (next_idx, nl) = advance_py_escape(bytes, idx);
          line += nl;
          idx = next_idx;
        } else if bytes[idx] == quote {
          idx += 1;
          break;
        } else {
          idx += 1;
        }
      }
    } else if b == b'#' {
      idx += 1;
      let start = idx;
      while idx < bytes.len() && bytes[idx] != b'\n' {
        idx += 1;
      }
      out.push((line, source[start..idx].to_owned()));
    } else {
      idx += 1;
    }
  }
  out
}

fn advance_py_escape(bytes: &[u8], idx: usize) -> (usize, usize) {
  if bytes.get(idx + 1) == Some(&b'\r') && bytes.get(idx + 2) == Some(&b'\n') {
    ((idx + 3).min(bytes.len()), 1)
  } else if bytes.get(idx + 1) == Some(&b'\n') {
    ((idx + 2).min(bytes.len()), 1)
  } else {
    ((idx + 2).min(bytes.len()), 0)
  }
}

fn validate_markdown_doc_ref_line(
  rel: &str,
  line_no: usize,
  line: &str,
  corpus: &ProofCorpus,
  diags: &mut Vec<Diagnostic>,
) {
  let mut offset = 0usize;
  while let Some(rel_pos) = line[offset..].find(DOC_REF_MARKER) {
    let abs_pos = offset + rel_pos;
    let before = &line[..abs_pos];
    let after = &line[abs_pos + DOC_REF_MARKER.len()..];
    offset = abs_pos + DOC_REF_MARKER.len();
    if after.starts_with('`') {
      continue;
    }
    if (before.ends_with("See ") || before.ends_with("See `")) && !before.ends_with("`See `") {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        "doc-ref-anchor",
        "Drop `See ` prefix before `doc-ref:` citations.",
      ));
    }
    let raw_token = after
      .trim_start()
      .split(|ch: char| ch.is_whitespace() || matches!(ch, ')' | '`' | '"' | '\'' | ',' | ';'))
      .next()
      .unwrap_or_default()
      .trim_end_matches("*/")
      .trim_end_matches(']');
    if raw_token.is_empty() {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        "doc-ref-anchor",
        "Empty or line-wrapped `doc-ref:`; keep `doc-ref: <id>#<slug>` on a single line.",
      ));
      continue;
    }
    if before.ends_with('`') && raw_token.ends_with('.') && !raw_token.ends_with("...") {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        "doc-ref-anchor",
        "Drop trailing period inside `` `doc-ref: <id>#<slug>` ``.",
      ));
    }
    let token = if raw_token.ends_with("...") {
      raw_token
    } else {
      raw_token.strip_suffix('.').unwrap_or(raw_token)
    };
    if token.contains(".md") || token.starts_with("docs/proofs/") {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        "doc-ref-anchor",
        format!("Use canonical short `<id>#<slug>` instead of filename in `doc-ref: {token}`."),
      ));
      continue;
    }
    if token.contains('<') {
      if let Some((id_part, _)) = token.split_once('#')
        && !id_part.contains('<')
        && !corpus.by_id.contains_key(id_part)
      {
        diags.push(Diagnostic::error(
          rel,
          line_no,
          "doc-ref-anchor",
          format!("Unknown proof ID '{id_part}' in `doc-ref: {token}`."),
        ));
      }
      continue;
    }
    let _verified = verify_short_target_against_corpus((rel, line_no), token, corpus, diags);
  }
}

fn verify_short_target_against_corpus(
  loc: (&str, usize),
  token: &str,
  corpus: &ProofCorpus,
  diags: &mut Vec<Diagnostic>,
) -> Option<(String, String)> {
  let (rel, line_no) = loc;
  if token.contains(".md") || token.starts_with("docs/proofs/") {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      "doc-ref-anchor",
      format!("Use canonical short `<id>#<slug>` instead of filename in `doc-ref: {token}`."),
    ));
    return None;
  }
  let Some((proof_id, slug)) = token.split_once('#') else {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      "doc-ref-anchor",
      format!("Malformed `doc-ref:` '{token}'; expected `<id>#<slug>`."),
    ));
    return None;
  };
  let Some(doc) = corpus.by_id.get(proof_id) else {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      "doc-ref-anchor",
      format!("Unknown proof ID '{proof_id}' in `doc-ref: {token}`."),
    ));
    return None;
  };
  if slug.is_empty() || !doc.theorem_slugs.contains(slug) {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      "doc-ref-anchor",
      format!(
        "Unknown `##` theorem anchor '#{slug}' in '{}' (`{proof_id}`); `doc-ref:` must cite a `##` theorem heading.",
        doc.rel_path
      ),
    ));
    return None;
  }
  Some((proof_id.to_owned(), slug.to_owned()))
}

#[cfg(test)]
#[path = "proofs_test.rs"]
mod tests;
