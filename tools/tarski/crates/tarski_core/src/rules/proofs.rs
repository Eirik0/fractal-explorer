//! Short `<id>#<slug>` `proof-ref:` grammar and GFM heading slug extractor.

use std::collections::BTreeSet;

use oxc_ast::Comment;
use pulldown_cmark::{Event, Options, Parser as MdParser, Tag, TagEnd};
use ruff_python_ast::token::{TokenKind, Tokens};
use ruff_text_size::Ranged;

use super::comments::SpannedComment;
use super::proof_symbols::{ProofCorpus, TheoremKeySet, slugify_gfm};
use super::text_fix::LineIndex;
use crate::config::{ProofsConfig, line_number_at_offset};
use crate::diagnostics::{ByteSpan, Diagnostic, RepoPath};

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
  fn from_config(config: &ProofsConfig) -> Self {
    Self {
      dir_prefix: config.dir_prefix(),
      marker: config.marker(),
      pill_prefix: config.pill_prefix(),
      plain_prefix: config.plain_prefix(),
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
    file: (&RepoPath, &str),
    comments: &[SpannedComment],
    record_non_test: bool,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let (path, source) = file;
    if !source.contains(&self.syntax.marker) {
      return;
    }
    let start_index = diagnostics.len();
    let lines: Vec<&str> = source.lines().collect();
    for entry in comments {
      let start_line = entry.line;
      let comment = entry.text.as_str();
      if !has_live_proof_ref(comment, &self.syntax.marker) {
        continue;
      }
      if comment.starts_with("/*") {
        let marker = &self.syntax.marker;
        diagnostics.push(Diagnostic::error(
          path,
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
        let previous = previous_rust_doc_body(&lines, start_line, prefix);
        self.check_doc_pill_line(
          (path, start_line),
          (body, previous),
          record_non_test,
          diagnostics,
        );
      } else {
        let body = comment.strip_prefix("//").unwrap_or(comment).trim();
        self.check_plain_line((path, start_line), (body, "//"), record_non_test, diagnostics);
      }
    }
    attach_trimmed_line_spans(source, &mut diagnostics[start_index..]);
  }

  pub(crate) fn check_ts_comments(
    &mut self,
    file: (&RepoPath, &str),
    comments: &[Comment],
    record_non_test: bool,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let (path, source) = file;
    if !source.contains(&self.syntax.marker) {
      return;
    }
    let start_index = diagnostics.len();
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
        self.check_plain_line((path, base_line), (body, "//"), record_non_test, diagnostics);
      } else if raw.starts_with("/**") {
        self.check_ts_jsdoc_block((path, base_line), raw, record_non_test, diagnostics);
      } else {
        let marker = &self.syntax.marker;
        let plain = &self.syntax.plain_prefix;
        diagnostics.push(Diagnostic::error(
          path,
          base_line,
          PROOF_REF_RULE,
          format!(
            "TypeScript `{marker}` citations must use `/** ... */` JSDoc pills or standalone `// {plain}<id>#<slug>` comments."
          ),
        ));
      }
    }
    attach_trimmed_line_spans(source, &mut diagnostics[start_index..]);
  }

  pub(crate) fn check_python_comments(
    &mut self,
    file: (&RepoPath, &str),
    tokens: &Tokens,
    record_non_test: bool,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let (path, source) = file;
    if !source.contains(&self.syntax.marker) {
      return;
    }
    let start_index = diagnostics.len();
    for token in tokens {
      if token.kind() != TokenKind::Comment {
        continue;
      }
      let start = token.start().to_usize().min(source.len());
      let end = token.end().to_usize().min(source.len()).max(start);
      let raw = &source[start..end];
      let body = raw.strip_prefix('#').unwrap_or(raw).trim_end_matches('\r');
      if has_live_proof_ref(body, &self.syntax.marker) {
        let line_no = line_number_at_offset(source, start);
        self.check_plain_line((path, line_no), (body.trim(), "#"), record_non_test, diagnostics);
      }
    }
    attach_trimmed_line_spans(source, &mut diagnostics[start_index..]);
  }

  pub(crate) fn check_markdown(
    &self,
    path: &RepoPath,
    markdown: &str,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    if !markdown.contains(&self.syntax.marker) {
      return;
    }
    let start_index = diagnostics.len();
    for (i, line) in markdown.lines().enumerate() {
      validate_markdown_proof_ref_line((path, i + 1), line, self.corpus, &self.syntax, diagnostics);
    }
    attach_trimmed_line_spans(markdown, &mut diagnostics[start_index..]);
  }

  fn check_ts_jsdoc_block(
    &mut self,
    location: (&RepoPath, usize),
    raw: &str,
    record_citation: bool,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let (path, base_line) = location;
    let mut previous_body: Option<String> = None;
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
          (path, base_line + offset),
          (s, previous_body.as_deref()),
          record_citation,
          diagnostics,
        );
      }
      if (offset > 0 && !(offset + 1 == total_lines && s.is_empty()))
        || (offset == 0 && !s.is_empty())
      {
        previous_body = Some(s.to_owned());
      }
    }
  }

  fn check_doc_pill_line(
    &mut self,
    location: (&RepoPath, usize),
    bodies: (&str, Option<&str>),
    record_citation: bool,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let (path, line) = location;
    let (body, previous_doc_body) = bodies;
    let marker = &self.syntax.marker;
    let plain = &self.syntax.plain_prefix;
    let Some(target) = strip_proof_ref_pill(body, &self.syntax.pill_prefix) else {
      diagnostics.push(Diagnostic::error(
        path,
        line,
        PROOF_REF_RULE,
        format!(
          "Doc-comment `{marker}` must be an exact whole-line `` `{plain}<id>#<slug>` `` pill with zero `See `, parens, or trailing period."
        ),
      ));
      return;
    };
    if let Some(previous) = previous_doc_body
      && !previous.is_empty()
      && strip_proof_ref_pill(previous, &self.syntax.pill_prefix).is_none()
    {
      diagnostics.push(Diagnostic::error(
        path,
        line,
        PROOF_REF_RULE,
        format!(
          "Doc-comment `` `{plain}<id>#<slug>` `` pill must be preceded by a blank doc-comment separator line or adjacent `{marker}` pill."
        ),
      ));
    }
    self.validate_target(location, target, record_citation, diagnostics);
  }

  fn check_plain_line(
    &mut self,
    location: (&RepoPath, usize),
    comment: (&str, &str),
    record_citation: bool,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    let (path, line) = location;
    let (body, comment_marker) = comment;
    let marker = &self.syntax.marker;
    let plain = &self.syntax.plain_prefix;
    let Some(target) = body.strip_prefix(plain) else {
      diagnostics.push(Diagnostic::error(
        path,
        line,
        PROOF_REF_RULE,
        format!(
          "Plain comment `{marker}` must be a standalone `{comment_marker} {plain}<id>#<slug>` line with zero backticks, parens, `See `, or trailing period."
        ),
      ));
      return;
    };
    if !is_valid_plain_proof_target(target) {
      diagnostics.push(Diagnostic::error(
        path,
        line,
        PROOF_REF_RULE,
        format!(
          "Plain comment `{marker}` must be a standalone `{comment_marker} {plain}<id>#<slug>` line with zero backticks, parens, or trailing period."
        ),
      ));
      return;
    }
    self.validate_target(location, target, record_citation, diagnostics);
  }

  fn validate_target(
    &mut self,
    location: (&RepoPath, usize),
    token: &str,
    record_citation: bool,
    diagnostics: &mut Vec<Diagnostic>,
  ) {
    if let Some(pair) =
      verify_short_target_against_corpus(location, token, self.corpus, &self.syntax, diagnostics)
      && record_citation
    {
      self.cited.insert(pair);
    }
  }
}

pub(super) fn has_live_proof_ref(text: &str, marker: &str) -> bool {
  let mut rest = text;
  while let Some(offset) = rest.find(marker) {
    rest = &rest[offset + marker.len()..];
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

pub(super) fn split_markdown_proof_raw_token(after_whitespace_trimmed: &str) -> &str {
  after_whitespace_trimmed
    .split(|character: char| {
      character.is_whitespace() || matches!(character, ')' | '`' | '"' | '\'' | ',' | ';')
    })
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

fn attach_trimmed_line_spans(source: &str, diagnostics: &mut [Diagnostic]) {
  if diagnostics.is_empty() {
    return;
  }
  let lines = LineIndex::new(source);
  for diagnostic in diagnostics {
    if diagnostic.span.is_none() && diagnostic.line >= 1 && diagnostic.line <= lines.line_count() {
      let line_text = lines.line_text(source, diagnostic.line);
      let trimmed = line_text.trim();
      let lead = line_text.len() - line_text.trim_start().len();
      let start = lines.line_start(diagnostic.line) + lead;
      diagnostic.span = Some(ByteSpan::new(start, start + trimmed.len()));
    }
  }
}

fn previous_rust_doc_body<'a>(
  lines: &[&'a str],
  start_line: usize,
  prefix: &str,
) -> Option<&'a str> {
  if start_line < 2 {
    return None;
  }
  let previous = lines.get(start_line - 2)?.trim_start();
  (rust_doc_prefix(previous) == Some(prefix)).then(|| previous[prefix.len()..].trim())
}

fn validate_markdown_proof_ref_line(
  location: (&RepoPath, usize),
  line: &str,
  corpus: &ProofCorpus,
  syntax: &ProofRefSyntax,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let (path, line_no) = location;
  let marker = &syntax.marker;
  let plain = &syntax.plain_prefix;
  let mut offset = 0usize;
  while let Some(relative_offset) = line[offset..].find(marker) {
    let absolute_offset = offset + relative_offset;
    let before = &line[..absolute_offset];
    let after = &line[absolute_offset + marker.len()..];
    offset = absolute_offset + marker.len();
    if after.starts_with('`') {
      continue;
    }
    if (before.ends_with("See ") || before.ends_with("See `")) && !before.ends_with("`See `") {
      diagnostics.push(Diagnostic::error(
        path,
        line_no,
        PROOF_REF_RULE,
        format!("Drop `See ` prefix before `{marker}` citations."),
      ));
    }
    let raw_token = split_markdown_proof_raw_token(after.trim_start());
    if raw_token.is_empty() {
      diagnostics.push(Diagnostic::error(
        path,
        line_no,
        PROOF_REF_RULE,
        format!("Empty or line-wrapped `{marker}`; keep `{plain}<id>#<slug>` on a single line."),
      ));
      continue;
    }
    if before.ends_with('`') && raw_token.ends_with('.') && !raw_token.ends_with("...") {
      diagnostics.push(Diagnostic::error(
        path,
        line_no,
        PROOF_REF_RULE,
        format!("Drop trailing period inside `` `{plain}<id>#<slug>` ``."),
      ));
    }
    let token = trim_markdown_proof_token_period(raw_token);
    if token.contains(".md") || token.starts_with(&syntax.dir_prefix) {
      diagnostics.push(Diagnostic::error(
        path,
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
        diagnostics.push(Diagnostic::error(
          path,
          line_no,
          PROOF_REF_RULE,
          format!("Unknown proof ID '{id_part}' in `{plain}{token}`."),
        ));
      }
      continue;
    }
    let _verified =
      verify_short_target_against_corpus((path, line_no), token, corpus, syntax, diagnostics);
  }
}

fn verify_short_target_against_corpus(
  location: (&RepoPath, usize),
  token: &str,
  corpus: &ProofCorpus,
  syntax: &ProofRefSyntax,
  diagnostics: &mut Vec<Diagnostic>,
) -> Option<(String, String)> {
  let (path, line_no) = location;
  let marker = &syntax.marker;
  let plain = &syntax.plain_prefix;
  if token.contains(".md") || token.starts_with(&syntax.dir_prefix) {
    diagnostics.push(Diagnostic::error(
      path,
      line_no,
      PROOF_REF_RULE,
      format!("Use canonical short `<id>#<slug>` instead of filename in `{plain}{token}`."),
    ));
    return None;
  }
  let Some((proof_id, slug)) = token.split_once('#') else {
    diagnostics.push(Diagnostic::error(
      path,
      line_no,
      PROOF_REF_RULE,
      format!("Malformed `{marker}` '{token}'; expected `<id>#<slug>`."),
    ));
    return None;
  };
  let Some(document) = corpus.by_id.get(proof_id) else {
    diagnostics.push(Diagnostic::error(
      path,
      line_no,
      PROOF_REF_RULE,
      format!("Unknown proof ID '{proof_id}' in `{plain}{token}`."),
    ));
    return None;
  };
  if slug.is_empty() || !document.theorem_slugs.contains(slug) {
    diagnostics.push(Diagnostic::error(
      path,
      line_no,
      PROOF_REF_RULE,
      format!(
        "Unknown `##` theorem anchor '#{slug}' in '{}' (`{proof_id}`); `{marker}` must cite a `##` theorem heading.",
        document.path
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
