//! Code-fence width, `doc-ref:` proof parity, Rust item-spacing & Stepdown, and TS Stepdown gates.

mod proof_symbols;
mod proofs;
mod rust;
mod rust_attrs;
mod rust_docs;
mod rust_spacing;
mod stepdown;
mod ts;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use self::proof_symbols::{check_proof_symbol_parity, load_proof_corpus};
use self::proofs::DocRefTracker;
pub(crate) use self::proofs::gfm_heading_slugs;
use crate::config::{RepoLintConfig, line_number_at_offset};
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::hygiene::is_test_like_path;
use crate::vfs::RepoVfs;

/// Run doc-fence, proof-parity, and Rust/TS Stepdown outline checks across `vfs`.
///
/// # Errors
///
/// Returns `LintError` when a tracked source, manifest, or proof file fails UTF-8 or TOML parsing.
pub fn check_outline(vfs: &RepoVfs, cfg: &RepoLintConfig) -> Result<Vec<Diagnostic>, LintError> {
  let files = vfs.files();
  let mut diags = Vec::new();
  let file_set: BTreeSet<&str> = files.iter().map(String::as_str).collect();
  let proof_corpus = load_proof_corpus(vfs, &mut diags)?;
  let crate_ext_deps = load_all_crate_external_deps(vfs)?;
  let mut tracker = DocRefTracker::new(&proof_corpus);

  for rel in files {
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or_default();
    let is_test = is_test_like_path(rel);
    if ext.eq_ignore_ascii_case("rs") {
      let content = vfs.read_utf8(rel)?;
      tracker.check_rust(rel, content, !is_test, &mut diags);
      if let Ok(parsed) = syn::parse_file(content) {
        rust_spacing::check_rust_item_spacing(rel, content, &parsed, &mut diags);
        if is_test {
          rust_attrs::check_rust_attr_order_and_derives(rel, &parsed, &mut diags);
        } else {
          let ext_crates = lookup_external_crates(rel, &crate_ext_deps);
          rust::check_rust_outline(rel, &parsed, ext_crates, &mut diags);
        }
      }
    } else if ext.eq_ignore_ascii_case("ts") {
      let content = vfs.read_utf8(rel)?;
      tracker.check_ts(rel, content, !is_test, &mut diags);
      if !is_test {
        ts::check_ts_outline(rel, content, &mut diags);
      }
    } else if ext.eq_ignore_ascii_case("py") {
      let content = vfs.read_utf8(rel)?;
      tracker.check_python(rel, content, !is_test, &mut diags);
    } else if ext.eq_ignore_ascii_case("md") && is_governed_markdown(rel) {
      let content = vfs.read_utf8(rel)?;
      if rel.starts_with("docs/") {
        check_markdown_fences(rel, content, cfg.general.max_doc_fence_columns, &mut diags);
      }
      tracker.check_markdown(rel, content, &mut diags);
    }
  }

  let cited_theorems = tracker.into_cited();
  check_proof_symbol_parity(vfs, &file_set, &proof_corpus, &cited_theorems, &mut diags)?;
  Ok(diags)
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

fn load_all_crate_external_deps(
  vfs: &RepoVfs,
) -> Result<BTreeMap<String, BTreeSet<String>>, LintError> {
  let mut map = BTreeMap::new();
  for rel in vfs.files() {
    if rel.ends_with("/Cargo.toml")
      && let Some(dir) = rel.strip_suffix("/Cargo.toml")
    {
      let raw = vfs.read_utf8(rel)?;
      let parsed: toml::Value = toml::from_str(raw)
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
