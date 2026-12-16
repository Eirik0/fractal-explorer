//! Short `<id>#<slug>` `proof-ref:` grammar and GFM heading slug extractor.

use std::collections::BTreeSet;

use oxc_ast::Comment;
use pulldown_cmark::{Event, Options, Parser as MdParser, Tag, TagEnd};

use super::comments::SpannedComment;
use super::proof_symbols::{ProofCorpus, TheoremKeySet, slugify_gfm};
use super::text_fix::LineIndex;
use crate::config::{ProofsConfig, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic};

const PROOF_REF_RULE: &str = "proof-ref-anchor";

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

struct ProofRefSyntax {
  dir_prefix: String,
  marker: String,
  pill_prefix: String,
  plain_prefix: String,
}

impl ProofRefSyntax {
  fn from_config(cfg: &ProofsConfig) -> Self {
    Self {
      dir_prefix: cfg.dir_prefix(),
      marker: cfg.marker(),
      pill_prefix: cfg.pill_prefix(),
      plain_prefix: cfg.plain_prefix(),
    }
  }
}

pub(crate) struct ProofRefTracker<'a> {
  corpus: &'a ProofCorpus,
  syntax: ProofRefSyntax,
  cited: TheoremKeySet,
}

impl<'a> ProofRefTracker<'a> {
  pub(crate) fn new(corpus: &'a ProofCorpus, proofs: &ProofsConfig) -> Self {
    Self { corpus, syntax: ProofRefSyntax::from_config(proofs), cited: TheoremKeySet::new() }
  }

  pub(crate) fn marker(&self) -> &str {
    &self.syntax.marker
  }

  pub(crate) fn into_cited(self) -> TheoremKeySet {
    self.cited
  }

  pub(crate) fn check_rust_comments(
    &mut self,
    file: (&str, &str),
    comments: &[SpannedComment],
    record_non_test: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    let (rel, source) = file;
    if !source.contains(&self.syntax.marker) {
      return;
    }
    let start_idx = diags.len();
    let lines: Vec<&str> = source.lines().collect();
    for entry in comments {
      let start_line = entry.line;
      let comment = entry.text.as_str();
      if !has_live_proof_ref(comment, &self.syntax.marker) {
        continue;
      }
      if comment.starts_with("/*") {
        let marker = &self.syntax.marker;
        diags.push(Diagnostic::error(
          rel,
          start_line,
          PROOF_REF_RULE,
          format!(
            "Rust `{marker}` citations must use `///`, `//!`, or `//` line comments rather than block comments."
          ),
        ));
        continue;
      }
      if let Some(prefix) = rust_doc_prefix(comment) {
        let body = comment[prefix.len()..].trim();
        let prev = prev_rust_doc_body(&lines, start_line, prefix);
        self.check_doc_pill_line((rel, start_line), (body, prev), record_non_test, diags);
      } else {
        let body = comment.strip_prefix("//").unwrap_or(comment).trim();
        self.check_plain_line((rel, start_line), (body, "//"), record_non_test, diags);
      }
    }
    attach_trimmed_line_spans(source, &mut diags[start_idx..]);
  }

  pub(crate) fn check_ts_comments(
    &mut self,
    file: (&str, &str),
    comments: &[Comment],
    record_non_test: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    let (rel, source) = file;
    if !source.contains(&self.syntax.marker) {
      return;
    }
    let start_idx = diags.len();
    for comment in comments {
      let start = usize::try_from(comment.span.start).unwrap_or(0);
      let end = usize::try_from(comment.span.end).unwrap_or(0).min(source.len());
      let raw = &source[start.min(end)..end];
      if !has_live_proof_ref(raw, &self.syntax.marker) {
        continue;
      }
      let base_line = line_number_at_offset(source, start);
      if comment.is_line() {
        let body = raw.strip_prefix("//").unwrap_or(raw).trim();
        self.check_plain_line((rel, base_line), (body, "//"), record_non_test, diags);
      } else if raw.starts_with("/**") {
        self.check_ts_jsdoc_block((rel, base_line), raw, record_non_test, diags);
      } else {
        let marker = &self.syntax.marker;
        let plain = &self.syntax.plain_prefix;
        diags.push(Diagnostic::error(
          rel,
          base_line,
          PROOF_REF_RULE,
          format!(
            "TypeScript `{marker}` citations must use `/** ... */` JSDoc pills or standalone `// {plain}<id>#<slug>` comments."
          ),
        ));
      }
    }
    attach_trimmed_line_spans(source, &mut diags[start_idx..]);
  }

  pub(crate) fn check_python(
    &mut self,
    rel: &str,
    source: &str,
    record_non_test: bool,
    diags: &mut Vec<Diagnostic>,
  ) {
    if !source.contains(&self.syntax.marker) {
      return;
    }
    let start_idx = diags.len();
    for (line_no, body_span) in scan_python_hash_comment_spans(source) {
      let body = &source[body_span.start()..body_span.end()];
      if has_live_proof_ref(body, &self.syntax.marker) {
        self.check_plain_line((rel, line_no), (body.trim(), "#"), record_non_test, diags);
      }
    }
    attach_trimmed_line_spans(source, &mut diags[start_idx..]);
  }

  pub(crate) fn check_markdown(&self, rel: &str, markdown: &str, diags: &mut Vec<Diagnostic>) {
    if !markdown.contains(&self.syntax.marker) {
      return;
    }
    let start_idx = diags.len();
    for (idx, line) in markdown.lines().enumerate() {
      validate_markdown_proof_ref_line((rel, idx + 1), line, self.corpus, &self.syntax, diags);
    }
    attach_trimmed_line_spans(markdown, &mut diags[start_idx..]);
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
      if has_live_proof_ref(s, &self.syntax.marker) {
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
    let marker = &self.syntax.marker;
    let plain = &self.syntax.plain_prefix;
    let Some(target) = strip_proof_ref_pill(body, &self.syntax.pill_prefix) else {
      diags.push(Diagnostic::error(
        rel,
        line,
        PROOF_REF_RULE,
        format!(
          "Doc-comment `{marker}` must be an exact whole-line `` `{plain}<id>#<slug>` `` pill with zero `See `, parens, or trailing period."
        ),
      ));
      return;
    };
    if let Some(prev) = prev_doc_body
      && !prev.is_empty()
      && strip_proof_ref_pill(prev, &self.syntax.pill_prefix).is_none()
    {
      diags.push(Diagnostic::error(
        rel,
        line,
        PROOF_REF_RULE,
        format!(
          "Doc-comment `` `{plain}<id>#<slug>` `` pill must be preceded by a blank doc-comment separator line or adjacent `{marker}` pill."
        ),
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
    let (body, comment_marker) = comment;
    let marker = &self.syntax.marker;
    let plain = &self.syntax.plain_prefix;
    let Some(target) = body.strip_prefix(plain) else {
      diags.push(Diagnostic::error(
        rel,
        line,
        PROOF_REF_RULE,
        format!(
          "Plain comment `{marker}` must be a standalone `{comment_marker} {plain}<id>#<slug>` line with zero backticks, parens, `See `, or trailing period."
        ),
      ));
      return;
    };
    if !is_valid_plain_proof_target(target) {
      diags.push(Diagnostic::error(
        rel,
        line,
        PROOF_REF_RULE,
        format!(
          "Plain comment `{marker}` must be a standalone `{comment_marker} {plain}<id>#<slug>` line with zero backticks, parens, or trailing period."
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
    if let Some(pair) =
      verify_short_target_against_corpus(loc, token, self.corpus, &self.syntax, diags)
      && record_citation
    {
      self.cited.insert(pair);
    }
  }
}

pub(super) fn has_live_proof_ref(text: &str, marker: &str) -> bool {
  let mut rest = text;
  while let Some(pos) = rest.find(marker) {
    rest = &rest[pos + marker.len()..];
    if !rest.starts_with('`') {
      return true;
    }
  }
  false
}

pub(super) fn rust_doc_prefix(comment: &str) -> Option<&'static str> {
  if comment.starts_with("//!") {
    Some("//!")
  } else if comment.starts_with("///") && !comment.starts_with("////") {
    Some("///")
  } else {
    None
  }
}

pub(super) fn strip_proof_ref_pill<'a>(trimmed: &'a str, pill_prefix: &str) -> Option<&'a str> {
  let inner = trimmed.strip_prefix(pill_prefix)?.strip_suffix('`')?;
  (!inner.is_empty()
    && !inner.contains('`')
    && !inner.chars().any(char::is_whitespace)
    && !inner.ends_with('.'))
  .then_some(inner)
}

pub(super) fn strip_plain_proof_ref<'a>(trimmed: &'a str, plain_prefix: &str) -> Option<&'a str> {
  trimmed.strip_prefix(plain_prefix).filter(|target| is_valid_plain_proof_target(target))
}

pub(super) fn split_markdown_proof_raw_token(after_ws_trimmed: &str) -> &str {
  after_ws_trimmed
    .split(|ch: char| ch.is_whitespace() || matches!(ch, ')' | '`' | '"' | '\'' | ',' | ';'))
    .next()
    .unwrap_or_default()
    .trim_end_matches("*/")
    .trim_end_matches(']')
}

pub(super) fn trim_markdown_proof_token_period(raw_token: &str) -> &str {
  if raw_token.ends_with("...") {
    raw_token
  } else {
    raw_token.strip_suffix('.').unwrap_or(raw_token)
  }
}

pub(super) fn scan_python_hash_comment_spans(source: &str) -> Vec<(usize, ByteSpan)> {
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
      let end = if idx > start && bytes[idx - 1] == b'\r' { idx - 1 } else { idx };
      out.push((line, ByteSpan::new(start, end)));
    } else {
      idx += 1;
    }
  }
  out
}

fn attach_trimmed_line_spans(source: &str, diags: &mut [Diagnostic]) {
  if diags.is_empty() {
    return;
  }
  let lines = LineIndex::new(source);
  for diag in diags {
    if diag.span.is_none() && diag.line >= 1 && diag.line <= lines.line_count() {
      let line_text = lines.line_text(source, diag.line);
      let trimmed = line_text.trim();
      let lead = line_text.len() - line_text.trim_start().len();
      let start = lines.line_start(diag.line) + lead;
      diag.span = Some(ByteSpan::new(start, start + trimmed.len()));
    }
  }
}

fn prev_rust_doc_body<'a>(lines: &[&'a str], start_line: usize, prefix: &str) -> Option<&'a str> {
  if start_line < 2 {
    return None;
  }
  let prev = lines.get(start_line - 2)?.trim_start();
  (rust_doc_prefix(prev) == Some(prefix)).then(|| prev[prefix.len()..].trim())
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

fn validate_markdown_proof_ref_line(
  loc: (&str, usize),
  line: &str,
  corpus: &ProofCorpus,
  syntax: &ProofRefSyntax,
  diags: &mut Vec<Diagnostic>,
) {
  let (rel, line_no) = loc;
  let marker = &syntax.marker;
  let plain = &syntax.plain_prefix;
  let mut offset = 0usize;
  while let Some(rel_pos) = line[offset..].find(marker) {
    let abs_pos = offset + rel_pos;
    let before = &line[..abs_pos];
    let after = &line[abs_pos + marker.len()..];
    offset = abs_pos + marker.len();
    if after.starts_with('`') {
      continue;
    }
    if (before.ends_with("See ") || before.ends_with("See `")) && !before.ends_with("`See `") {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        PROOF_REF_RULE,
        format!("Drop `See ` prefix before `{marker}` citations."),
      ));
    }
    let raw_token = split_markdown_proof_raw_token(after.trim_start());
    if raw_token.is_empty() {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        PROOF_REF_RULE,
        format!("Empty or line-wrapped `{marker}`; keep `{plain}<id>#<slug>` on a single line."),
      ));
      continue;
    }
    if before.ends_with('`') && raw_token.ends_with('.') && !raw_token.ends_with("...") {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        PROOF_REF_RULE,
        format!("Drop trailing period inside `` `{plain}<id>#<slug>` ``."),
      ));
    }
    let token = trim_markdown_proof_token_period(raw_token);
    if token.contains(".md") || token.starts_with(&syntax.dir_prefix) {
      diags.push(Diagnostic::error(
        rel,
        line_no,
        PROOF_REF_RULE,
        format!("Use canonical short `<id>#<slug>` instead of filename in `{plain}{token}`."),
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
          PROOF_REF_RULE,
          format!("Unknown proof ID '{id_part}' in `{plain}{token}`."),
        ));
      }
      continue;
    }
    let _verified =
      verify_short_target_against_corpus((rel, line_no), token, corpus, syntax, diags);
  }
}

fn verify_short_target_against_corpus(
  loc: (&str, usize),
  token: &str,
  corpus: &ProofCorpus,
  syntax: &ProofRefSyntax,
  diags: &mut Vec<Diagnostic>,
) -> Option<(String, String)> {
  let (rel, line_no) = loc;
  let marker = &syntax.marker;
  let plain = &syntax.plain_prefix;
  if token.contains(".md") || token.starts_with(&syntax.dir_prefix) {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      PROOF_REF_RULE,
      format!("Use canonical short `<id>#<slug>` instead of filename in `{plain}{token}`."),
    ));
    return None;
  }
  let Some((proof_id, slug)) = token.split_once('#') else {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      PROOF_REF_RULE,
      format!("Malformed `{marker}` '{token}'; expected `<id>#<slug>`."),
    ));
    return None;
  };
  let Some(doc) = corpus.by_id.get(proof_id) else {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      PROOF_REF_RULE,
      format!("Unknown proof ID '{proof_id}' in `{plain}{token}`."),
    ));
    return None;
  };
  if slug.is_empty() || !doc.theorem_slugs.contains(slug) {
    diags.push(Diagnostic::error(
      rel,
      line_no,
      PROOF_REF_RULE,
      format!(
        "Unknown `##` theorem anchor '#{slug}' in '{}' (`{proof_id}`); `{marker}` must cite a `##` theorem heading.",
        doc.rel_path
      ),
    ));
    return None;
  }
  Some((proof_id.to_owned(), slug.to_owned()))
}

fn is_valid_plain_proof_target(target: &str) -> bool {
  !target.is_empty()
    && !target.chars().any(char::is_whitespace)
    && !target.contains(['`', '(', ')', ',', ';'])
    && !target.ends_with('.')
}

#[cfg(test)]
#[path = "proofs_test.rs"]
mod tests;
