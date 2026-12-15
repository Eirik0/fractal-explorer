//! Code-fence width, `proof-ref:` proof parity, Rust item-spacing & Stepdown, and TS Stepdown
//! gates.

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

use self::proof_symbols::{
  ProofCorpus,
  check_proof_document_symbols_file,
  check_proof_symbol_parity,
  load_proof_corpus,
};
use self::proofs::ProofRefTracker;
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
  let mut diags = Vec::new();
  let proof_corpus = load_proof_corpus(vfs, &cfg.proofs, &mut diags)?;
  let crate_ext_deps = load_all_crate_external_deps(vfs)?;
  let mut pass = OutlinePass {
    cfg,
    proofs_prefix: cfg.proofs.dir_prefix(),
    tracker: ProofRefTracker::new(&proof_corpus, &cfg.proofs),
    diags,
  };

  for rel in vfs.files() {
    let ext_crates = lookup_external_crates(rel, &crate_ext_deps);
    pass.check_file_entry(vfs, rel, ext_crates)?;
  }

  let cited_theorems = pass.tracker.into_cited();
  check_proof_symbol_parity(vfs, &proof_corpus, &cfg.proofs, &cited_theorems, &mut pass.diags)?;
  Ok(pass.diags)
}

pub(crate) fn check_outline_file(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  rel_path: &str,
) -> Result<Vec<Diagnostic>, LintError> {
  let norm = normalize_rel_path(rel_path);
  if !vfs.is_file(&norm) {
    return Ok(Vec::new());
  }
  let proofs_prefix = cfg.proofs.dir_prefix();
  let is_proof_doc = norm.starts_with(&proofs_prefix)
    && Path::new(&norm).extension().is_some_and(|e| e.eq_ignore_ascii_case("md"));
  let marker = cfg.proofs.marker();
  let needs_proof_corpus = is_proof_doc
    || vfs
      .read_bytes(&norm)
      .and_then(|bytes| std::str::from_utf8(bytes).ok())
      .is_some_and(|src| src.contains(&marker));

  let mut corpus_diags = Vec::new();
  let proof_corpus = if needs_proof_corpus {
    let loaded = load_proof_corpus(vfs, &cfg.proofs, &mut corpus_diags)?;
    corpus_diags.retain(|diag| diag.file == norm);
    loaded
  } else {
    ProofCorpus::default()
  };

  let ext_crates = load_enclosing_crate_external_deps(vfs, &norm)?;
  let mut pass = OutlinePass {
    cfg,
    proofs_prefix,
    tracker: ProofRefTracker::new(&proof_corpus, &cfg.proofs),
    diags: corpus_diags,
  };
  pass.check_file_entry(vfs, &norm, ext_crates.as_ref())?;
  if is_proof_doc {
    check_proof_document_symbols_file(vfs, &proof_corpus, &cfg.proofs, &norm, &mut pass.diags)?;
  }
  Ok(pass.diags)
}

struct OutlinePass<'a> {
  cfg: &'a RepoLintConfig,
  proofs_prefix: String,
  tracker: ProofRefTracker<'a>,
  diags: Vec<Diagnostic>,
}

impl OutlinePass<'_> {
  fn check_file_entry(
    &mut self,
    vfs: &RepoVfs,
    rel: &str,
    ext_crates: Option<&BTreeSet<String>>,
  ) -> Result<(), LintError> {
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or_default();
    let is_test = is_test_like_path(rel);
    if ext.eq_ignore_ascii_case("rs") {
      let content = vfs.read_utf8(rel)?;
      self.tracker.check_rust(rel, content, !is_test, &mut self.diags);
      if let Ok(parsed) = syn::parse_file(content) {
        rust_spacing::check_rust_item_spacing(rel, content, &parsed, &mut self.diags);
        if is_test {
          rust_attrs::check_rust_attr_order_and_derives(rel, &parsed, &mut self.diags);
        } else {
          rust::check_rust_outline(rel, &parsed, ext_crates, &mut self.diags);
        }
      }
    } else if ext.eq_ignore_ascii_case("ts") {
      let content = vfs.read_utf8(rel)?;
      self.tracker.check_ts(rel, content, !is_test, &mut self.diags);
      if !is_test {
        ts::check_ts_outline(rel, content, &mut self.diags);
      }
    } else if ext.eq_ignore_ascii_case("py") {
      let content = vfs.read_utf8(rel)?;
      self.tracker.check_python(rel, content, !is_test, &mut self.diags);
    } else if ext.eq_ignore_ascii_case("md") && is_governed_markdown(rel, &self.proofs_prefix) {
      let content = vfs.read_utf8(rel)?;
      if rel.starts_with("docs/") || rel.starts_with(&self.proofs_prefix) {
        check_markdown_fences(
          rel,
          content,
          self.cfg.general.max_doc_fence_columns,
          &mut self.diags,
        );
      }
      self.tracker.check_markdown(rel, content, &mut self.diags);
    }
    Ok(())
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

fn load_all_crate_external_deps(
  vfs: &RepoVfs,
) -> Result<BTreeMap<String, BTreeSet<String>>, LintError> {
  let mut map = BTreeMap::new();
  for rel in vfs.files() {
    if rel.ends_with("/Cargo.toml")
      && let Some(dir) = rel.strip_suffix("/Cargo.toml")
    {
      map.insert(normalize_rel_path(dir), parse_crate_external_deps(vfs, rel)?);
    }
  }
  Ok(map)
}

fn load_enclosing_crate_external_deps(
  vfs: &RepoVfs,
  rel_rs: &str,
) -> Result<Option<BTreeSet<String>>, LintError> {
  let is_prod_rs = Path::new(rel_rs).extension().is_some_and(|e| e.eq_ignore_ascii_case("rs"))
    && !is_test_like_path(rel_rs);
  if !is_prod_rs {
    return Ok(None);
  }
  let enclosing = vfs
    .files()
    .iter()
    .filter_map(|rel| rel.strip_suffix("/Cargo.toml").map(|dir| (dir, rel.as_str())))
    .filter(|(dir, _)| rel_rs.starts_with(&format!("{dir}/")))
    .max_by_key(|(dir, _)| dir.len());
  match enclosing {
    Some((_, manifest_rel)) => parse_crate_external_deps(vfs, manifest_rel).map(Some),
    None => Ok(None),
  }
}

fn parse_crate_external_deps(
  vfs: &RepoVfs,
  manifest_rel: &str,
) -> Result<BTreeSet<String>, LintError> {
  let raw = vfs.read_utf8(manifest_rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: manifest_rel.to_owned(), message: err.to_string() })?;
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
  Ok(deps)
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
