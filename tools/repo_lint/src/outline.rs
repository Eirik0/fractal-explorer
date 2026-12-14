//! Code-fence width, `doc-ref:` proof anchor, Rust item-spacing & Stepdown, and TS Stepdown gates.

mod rust;
mod rust_attrs;
mod rust_docs;
mod rust_spacing;
mod stepdown;
mod ts;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::config::{
  Diagnostic,
  LintError,
  RepoLintConfig,
  line_number_at_offset,
  normalize_rel_path,
};
use crate::hygiene::{is_test_like_path, scan_rust_comments};
use crate::repo_io::read_utf8;

const DOC_REF_MARKER: &str = "doc-ref:";

pub(crate) fn check_outline(
  repo_root: &Path,
  cfg: &RepoLintConfig,
  files: &[String],
) -> Result<Vec<Diagnostic>, LintError> {
  let mut diags = Vec::new();
  let proof_anchors = load_proof_anchors(repo_root, files)?;
  let crate_ext_deps = load_all_crate_external_deps(repo_root, files)?;

  for rel in files {
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if ext.eq_ignore_ascii_case("rs") {
      let content = read_utf8(&repo_root.join(rel))?;
      check_rust_doc_refs(rel, &content, &proof_anchors, &mut diags);
      if let Ok(parsed) = syn::parse_file(&content) {
        rust_spacing::check_rust_item_spacing(rel, &content, &parsed, &mut diags);
        if is_test_like_path(rel) {
          rust_attrs::check_rust_attr_order_and_derives(rel, &parsed, &mut diags);
        } else {
          let ext_crates = lookup_external_crates(rel, &crate_ext_deps);
          rust::check_rust_outline(rel, &parsed, ext_crates, &mut diags);
        }
      }
    } else if ext.eq_ignore_ascii_case("ts") {
      let content = read_utf8(&repo_root.join(rel))?;
      if !is_test_like_path(rel) {
        ts::check_ts_outline(rel, &content, &mut diags);
      }
    } else if ext.eq_ignore_ascii_case("md") && is_governed_markdown(rel) {
      let content = read_utf8(&repo_root.join(rel))?;
      if rel.starts_with("docs/") {
        check_markdown_fences(rel, &content, cfg.general.max_doc_fence_columns, &mut diags);
      }
      check_markdown_doc_refs(rel, &content, &proof_anchors, &mut diags);
    }
  }
  Ok(diags)
}

#[must_use]
pub(crate) fn gfm_heading_slugs(markdown: &str) -> BTreeSet<String> {
  let mut slugs = BTreeSet::new();
  let mut in_heading = false;
  let mut heading_text = String::new();

  for event in Parser::new_ext(markdown, Options::all()) {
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

fn load_proof_anchors(
  repo_root: &Path,
  files: &[String],
) -> Result<BTreeMap<String, BTreeSet<String>>, LintError> {
  let mut map = BTreeMap::new();
  for rel in files {
    if let Some(rest) = rel.strip_prefix("docs/proofs/")
      && Path::new(rest).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
    {
      let content = read_utf8(&repo_root.join(rel))?;
      map.insert(rest.to_owned(), gfm_heading_slugs(&content));
    }
  }
  Ok(map)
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

fn is_governed_markdown(rel: &str) -> bool {
  matches!(rel, "AGENTS.md" | "README.md")
    || rel.starts_with("docs/")
    || rel.starts_with(".agents/")
}

struct DocRefContext<'a> {
  rel: &'a str,
  is_markdown: bool,
  proof_anchors: &'a BTreeMap<String, BTreeSet<String>>,
}

fn check_rust_doc_refs(
  rel: &str,
  source: &str,
  proof_anchors: &BTreeMap<String, BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) {
  let ctx = DocRefContext { rel, is_markdown: false, proof_anchors };
  for (start_line, comment) in scan_rust_comments(source) {
    for (offset, line) in comment.lines().enumerate() {
      validate_doc_refs_in_line(&ctx, start_line + offset, line, diags);
    }
  }
}

fn check_markdown_doc_refs(
  rel: &str,
  markdown: &str,
  proof_anchors: &BTreeMap<String, BTreeSet<String>>,
  diags: &mut Vec<Diagnostic>,
) {
  let ctx = DocRefContext { rel, is_markdown: true, proof_anchors };
  for (idx, line) in markdown.lines().enumerate() {
    validate_doc_refs_in_line(&ctx, idx + 1, line, diags);
  }
}

fn validate_doc_refs_in_line(
  ctx: &DocRefContext<'_>,
  line_no: usize,
  text: &str,
  diags: &mut Vec<Diagnostic>,
) {
  let mut rest = text;
  while let Some(pos) = rest.find(DOC_REF_MARKER) {
    rest = &rest[pos + DOC_REF_MARKER.len()..];
    if rest.starts_with('`') {
      continue;
    }
    let raw_token = rest
      .trim_start()
      .split(|ch: char| ch.is_whitespace() || matches!(ch, ')' | '`' | '"' | '\'' | ',' | ';'))
      .next()
      .unwrap_or_default();
    let trimmed_closers = raw_token.trim_end_matches("*/").trim_end_matches(']');
    let token = if trimmed_closers.ends_with("...") {
      trimmed_closers
    } else {
      trimmed_closers.strip_suffix('.').unwrap_or(trimmed_closers)
    };
    if ctx.is_markdown && token.contains('<') {
      continue;
    }
    if token.is_empty() {
      diags.push(Diagnostic::error(
        ctx.rel,
        line_no,
        "doc-ref-anchor",
        "Empty or line-wrapped `doc-ref:`; keep `doc-ref: <proof_file.md>#<heading-anchor>` on a single line.".to_owned(),
      ));
      continue;
    }
    let normalized = token.strip_prefix("docs/proofs/").unwrap_or(token);
    let Some((doc_file, anchor)) = normalized.split_once('#') else {
      diags.push(Diagnostic::error(
        ctx.rel,
        line_no,
        "doc-ref-anchor",
        format!("Malformed `doc-ref:` '{token}'; expected `<proof_file.md>#<heading-anchor>`."),
      ));
      continue;
    };
    let Some(anchors) = ctx.proof_anchors.get(doc_file) else {
      diags.push(Diagnostic::error(
        ctx.rel,
        line_no,
        "doc-ref-anchor",
        format!("Unknown proof file '{doc_file}' in `doc-ref: {token}`."),
      ));
      continue;
    };
    if ctx.is_markdown && anchor == "..." {
      continue;
    }
    if !anchors.contains(anchor) {
      diags.push(Diagnostic::error(
        ctx.rel,
        line_no,
        "doc-ref-anchor",
        format!("Unknown heading anchor '#{anchor}' in `docs/proofs/{doc_file}`."),
      ));
    }
  }
}

fn slugify_gfm(heading: &str) -> String {
  let mut out = String::with_capacity(heading.len());
  for ch in heading.chars() {
    if ch.is_alphanumeric() || ch == '_' {
      out.extend(ch.to_lowercase());
    } else if ch == ' ' || ch == '-' {
      out.push('-');
    }
  }
  out.trim_matches('-').to_owned()
}

fn load_all_crate_external_deps(
  repo_root: &Path,
  files: &[String],
) -> Result<BTreeMap<String, BTreeSet<String>>, LintError> {
  let mut map = BTreeMap::new();
  for rel in files {
    if rel.ends_with("/Cargo.toml")
      && let Some(dir) = rel.strip_suffix("/Cargo.toml")
    {
      let raw = read_utf8(&repo_root.join(rel))?;
      let parsed: toml::Value = toml::from_str(&raw)
        .map_err(|err| LintError::Parse { path: rel.clone(), message: err.to_string() })?;
      let mut deps = BTreeSet::from([
        "alloc".to_owned(),
        "core".to_owned(),
        "proc_macro".to_owned(),
        "std".to_owned(),
        "test".to_owned(),
      ]);
      for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = parsed.get(section).and_then(toml::Value::as_table) {
          for key in table.keys() {
            deps.insert(key.replace('-', "_"));
          }
        }
      }
      map.insert(normalize_rel_path(dir), deps);
    }
  }
  Ok(map)
}

fn lookup_external_crates<'a>(
  rel_rs: &str,
  by_dir: &'a BTreeMap<String, BTreeSet<String>>,
) -> Option<&'a BTreeSet<String>> {
  by_dir
    .iter()
    .filter(|(dir, _)| rel_rs.starts_with(&format!("{dir}/")))
    .max_by_key(|(dir, _)| dir.len())
    .map(|(_, set)| set)
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
